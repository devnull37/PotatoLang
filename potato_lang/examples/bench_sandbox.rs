//! Sandbox benchmark and security proof driver (the PotatoLang half of `bench/sandbox/run.py`).
//!
//! cargo build --release --example bench_sandbox
//! target/release/examples/bench_sandbox BENCH_DIR DATA_DIR > results.json
//!
//! BENCH_DIR is `bench/sandbox` (it reads `workloads/*.py`); DATA_DIR holds `sales.csv` and
//! `events.json`, which are mounted as read-only virtual files. Prints one JSON object: in-process
//! eval and eval_compiled latency, 2-thread concurrent throughput, the workloads (`classes`, `text` and `simulation`
//! run on the full engine), the
//! security matrix and SandboxWorkspace snapshot/fork timings. The CPython baselines and the CLI process timings live in `run.py`.
use potatolang::sandbox::{Dialect, ExecutionReceipt, Sandbox, SandboxPolicy, SandboxWorkspace};
use std::time::{Duration, Instant};

// Meter the live heap so the memory budget (R224) holds for everything a program allocates.
#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

const LATENCY_RUNS: usize = 500;
/// Sub-microsecond paths are timed in batches (a clock read per run would be a large share).
const BATCHES: usize = 50;
const BATCH: usize = 1000;
const LATENCY_WARMUP: usize = 20;
const WORKLOAD_RUNS: usize = 7;
const CONCURRENT_SCRIPTS: usize = 100;
const CONCURRENT_THREADS: usize = 2;
/// Workloads keep every meter on; only the fuel and time budgets are raised from `strict()`.
const WORKLOAD_FUEL: u64 = 500_000_000;
const WORKLOAD_TIMEOUT: Duration = Duration::from_secs(10);
/// Snapshot and fork calls timed one by one on the workspace below.
const WORKSPACE_RUNS: usize = 500;
/// The workspace state for the snapshot/fork timings (run.py times the Python package on the same state).
const WORKSPACE_STATE: &str = "import numpy as np\nxs = list(range(100000))\nd = {\"k\" + str(i): i for i in range(10000)}\nm = np.zeros((256, 256))\n";
const WORKSPACE_CHECK: &str = "[len(xs), xs[0], xs[-1], len(d), d[\"k0\"], float(np.sum(m))]";
const WORKSPACE_MUTATE: &str = "xs[0] = -1\nxs.append(7)\nd[\"k0\"] = -1\nd[\"new\"] = 1\nm[0, 0] = 5.0\n";

fn median(xs: &[f64]) -> f64 {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

fn percentile(xs: &[f64], p: f64) -> f64 {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn jstr(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn jnums(xs: &[f64]) -> String {
    format!("[{}]", xs.iter().map(|x| format!("{x:.3}")).collect::<Vec<_>>().join(","))
}

fn jstrs(xs: &[String]) -> String {
    format!("[{}]", xs.iter().map(|s| jstr(s)).collect::<Vec<_>>().join(","))
}

fn code(r: &ExecutionReceipt) -> String {
    r.error.as_ref().map(|e| e.code.clone()).unwrap_or_default()
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

// ---------------------------------------------------------------------------------------------
// a. in-process eval latency

/// The same program as text the sandbox has not seen: a thread keeps its last compiled programs,
/// so an equal source would skip parse, check and compile.
fn unseen(source: &str) -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    format!("{source}  # {}", N.fetch_add(1, Ordering::Relaxed))
}

fn latency() -> String {
    let mut sb = Sandbox::strict_python();
    let mut new_us = Vec::with_capacity(LATENCY_RUNS);
    for i in 0..LATENCY_WARMUP + LATENCY_RUNS {
        let src = unseen("1 + 2 * 3");
        let t = Instant::now();
        let r = sb.eval(&src);
        let us = t.elapsed().as_secs_f64() * 1e6;
        assert!(r.ok && r.result_json == "7", "{}", r.to_json());
        if i >= LATENCY_WARMUP {
            new_us.push(us);
        }
    }
    for _ in 0..LATENCY_WARMUP {
        assert_eq!(sb.eval("1 + 2 * 3").result_json, "7");
    }
    let mut us = Vec::with_capacity(LATENCY_RUNS);
    for _ in 0..LATENCY_RUNS {
        let t = Instant::now();
        let r = sb.eval("1 + 2 * 3");
        us.push(t.elapsed().as_secs_f64() * 1e6);
        assert!(r.ok && r.result_json == "7", "{}", r.to_json());
    }
    // The same source compiled once (Sandbox::compile), then run with eval_compiled.
    let program = sb.compile("1 + 2 * 3").unwrap_or_else(|r| panic!("{}", r.to_json()));
    for _ in 0..LATENCY_WARMUP {
        assert_eq!(sb.eval_compiled(&program).result_json, "7");
    }
    let mut cus = Vec::with_capacity(LATENCY_RUNS);
    for _ in 0..LATENCY_RUNS {
        let t = Instant::now();
        let r = sb.eval_compiled(&program);
        cus.push(t.elapsed().as_secs_f64() * 1e6);
        assert!(r.ok && r.result_json == "7", "{}", r.to_json());
    }
    // Mean per run over batches of BATCH runs: eval_compiled, and a reusable runner's full
    // receipt (run) and value-only (run_value) paths.
    let mut runner = sb.runner();
    assert_eq!(runner.run(&program).result_json, "7");
    assert!(matches!(runner.run_value(&program), Ok(ptl_rt::Value::Int(7))));
    let batches = |f: &mut dyn FnMut()| -> Vec<f64> {
        (0..BATCHES)
            .map(|_| {
                let t = Instant::now();
                for _ in 0..BATCH {
                    f();
                }
                t.elapsed().as_secs_f64() * 1e6 / BATCH as f64
            })
            .collect()
    };
    let compiled_batch = batches(&mut || {
        std::hint::black_box(sb.eval_compiled(&program));
    });
    let run_batch = batches(&mut || {
        std::hint::black_box(runner.run(&program));
    });
    let value_batch = batches(&mut || {
        let _ = std::hint::black_box(runner.run_value(&program));
    });
    format!(
        "{{\"source\":\"1 + 2 * 3\",\"runs\":{},\"warmup\":{},\"new_median_us\":{:.1},\"new_p90_us\":{:.1},\"median_us\":{:.1},\"p90_us\":{:.1},\"min_us\":{:.1},\"compiled_median_us\":{:.2},\"compiled_p90_us\":{:.2},\"compiled_min_us\":{:.2},\"batches\":{},\"batch\":{},\"compiled_batch_median_us\":{:.3},\"runner_run_batch_median_us\":{:.3},\"runner_value_batch_median_us\":{:.3}}}",
        LATENCY_RUNS,
        LATENCY_WARMUP,
        median(&new_us),
        percentile(&new_us, 0.9),
        median(&us),
        percentile(&us, 0.9),
        us.iter().cloned().fold(f64::INFINITY, f64::min),
        median(&cus),
        percentile(&cus, 0.9),
        cus.iter().cloned().fold(f64::INFINITY, f64::min),
        BATCHES,
        BATCH,
        median(&compiled_batch),
        median(&run_batch),
        median(&value_batch)
    )
}

// ---------------------------------------------------------------------------------------------
// b. concurrent throughput

fn run_batch(source: &str, threads: usize, compiled: bool) -> (f64, usize, String) {
    // One program compiled before the clock starts, shared by every thread.
    let program = compiled.then(|| Sandbox::strict_python().compile(source).unwrap_or_else(|r| panic!("{}", r.to_json())));
    let t = Instant::now();
    let per = CONCURRENT_SCRIPTS / threads;
    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let src = source.to_string();
            let program = program.clone();
            std::thread::spawn(move || {
                let mut sb = Sandbox::strict_python();
                let mut ok = 0;
                let mut out = String::new();
                let sources: Vec<String> = (0..per).map(|_| unseen(src.trim_end())).collect();
                for src in &sources {
                    let r = match &program {
                        Some(p) => sb.eval_compiled(p),
                        None => sb.eval(src),
                    };
                    if r.ok {
                        ok += 1;
                        out = r.stdout;
                    }
                }
                (ok, out)
            })
        })
        .collect();
    let mut ok = 0;
    let mut out = String::new();
    for h in handles {
        let (n, o) = h.join().unwrap();
        ok += n;
        out = o;
    }
    (ms(t.elapsed()), ok, out)
}

fn concurrency(bench: &str) -> String {
    let src = read(&format!("{bench}/workloads/concurrent.py"));
    run_batch(&src, CONCURRENT_THREADS, false); // warm the page cache and allocator
    let (one_ms, one_ok, _) = run_batch(&src, 1, false);
    let (two_ms, two_ok, out) = run_batch(&src, CONCURRENT_THREADS, false);
    run_batch(&src, CONCURRENT_THREADS, true);
    let (c_ms, c_ok, c_out) = run_batch(&src, CONCURRENT_THREADS, true);
    assert_eq!(c_out, out);
    format!(
        "{{\"scripts\":{},\"threads\":{},\"wall_ms\":{:.2},\"scripts_per_sec\":{:.1},\"ok\":{},\"one_thread_wall_ms\":{:.2},\"one_thread_ok\":{},\"compiled_wall_ms\":{:.2},\"compiled_ok\":{},\"stdout\":{}}}",
        CONCURRENT_SCRIPTS,
        CONCURRENT_THREADS,
        two_ms,
        CONCURRENT_SCRIPTS as f64 / (two_ms / 1000.0),
        two_ok,
        one_ms,
        one_ok,
        c_ms,
        c_ok,
        jstr(&out)
    )
}

// ---------------------------------------------------------------------------------------------
// c. data, numeric and tensor workloads

fn workload(name: &str, source: &str, data: &str) -> String {
    let policy = SandboxPolicy::strict_python().with_fuel(Some(WORKLOAD_FUEL)).with_timeout(Some(WORKLOAD_TIMEOUT));
    let mut sb = Sandbox::new(policy)
        .with_read_only_file("data/sales.csv", read(&format!("{data}/sales.csv")))
        .with_read_only_file("data/events.json", read(&format!("{data}/events.json")));
    let first = sb.eval(source);
    assert!(first.ok, "{name}: {}", first.to_json());
    let mut wall = Vec::new();
    let mut exec = Vec::new();
    let mut last = first;
    for _ in 0..WORKLOAD_RUNS {
        let src = unseen(source.trim_end());
        let t = Instant::now();
        let r = sb.eval(&src);
        wall.push(ms(t.elapsed()));
        exec.push(r.elapsed_ms);
        assert!(r.ok && r.stdout == last.stdout, "{name}: {}", r.to_json());
        last = r;
    }
    // Compiled once, run again (no parse, check or bytecode compile per run).
    let program = sb.compile(source).unwrap_or_else(|r| panic!("{name}: {}", r.to_json()));
    assert_eq!(sb.eval_compiled(&program).stdout, last.stdout);
    let mut compiled = Vec::new();
    for _ in 0..WORKLOAD_RUNS {
        let t = Instant::now();
        let r = sb.eval_compiled(&program);
        compiled.push(ms(t.elapsed()));
        assert!(r.ok && r.stdout == last.stdout, "{name}: {}", r.to_json());
    }
    format!(
        "{{\"name\":{},\"runs\":{},\"eval_ms\":{},\"median_eval_ms\":{:.3},\"exec_ms\":{},\"median_exec_ms\":{:.3},\"compiled_ms\":{},\"median_compiled_ms\":{:.3},\"fuel_used\":{},\"memory_peak_bytes\":{},\"native_calls\":{},\"stdout\":{}}}",
        jstr(name),
        WORKLOAD_RUNS,
        jnums(&wall),
        median(&wall),
        jnums(&exec),
        median(&exec),
        jnums(&compiled),
        median(&compiled),
        last.fuel_used,
        last.memory_peak_bytes,
        last.native_calls,
        jstr(&last.stdout)
    )
}

// ---------------------------------------------------------------------------------------------
// e. workspace snapshot and fork (run after the security matrix)

#[track_caller]
fn ws_result(ws: &mut SandboxWorkspace, code: &str) -> String {
    let r = ws.eval(code);
    assert!(r.ok, "{code}: {}", r.to_json());
    r.result_json
}

fn workspace() -> String {
    let mut ws = Sandbox::strict_python().workspace();
    let r = ws.eval(WORKSPACE_STATE);
    assert!(r.ok, "{}", r.to_json());
    let base = ws_result(&mut ws, WORKSPACE_CHECK);
    assert_eq!(base, "[100000, 0, 99999, 10000, 0, 0.0]");
    for _ in 0..LATENCY_WARMUP {
        std::hint::black_box(ws.snapshot().fork());
    }
    let mut snap_us = Vec::with_capacity(WORKSPACE_RUNS);
    for _ in 0..WORKSPACE_RUNS {
        let t = Instant::now();
        let snap = ws.snapshot();
        snap_us.push(t.elapsed().as_secs_f64() * 1e6);
        drop(std::hint::black_box(snap));
    }
    let snap = ws.snapshot();
    let mut fork_us = Vec::with_capacity(WORKSPACE_RUNS);
    for _ in 0..WORKSPACE_RUNS {
        let t = Instant::now();
        let fork = snap.fork();
        fork_us.push(t.elapsed().as_secs_f64() * 1e6);
        drop(std::hint::black_box(fork));
    }
    // A fork that writes to every value leaves the snapshot and the original untouched.
    let mut fork = snap.fork();
    let r = fork.eval(WORKSPACE_MUTATE);
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(ws_result(&mut fork, WORKSPACE_CHECK), "[100001, -1, 7, 10001, -1, 5.0]");
    let isolated = ws_result(&mut snap.fork(), WORKSPACE_CHECK) == base && ws_result(&mut ws, WORKSPACE_CHECK) == base;
    assert!(isolated, "a fork's writes reached the snapshot or the original");
    format!(
        "{{\"state\":{},\"runs\":{},\"snapshot_median_us\":{:.3},\"snapshot_p90_us\":{:.3},\"fork_median_us\":{:.3},\"fork_p90_us\":{:.3},\"fork_isolated\":{}}}",
        jstr(WORKSPACE_STATE),
        WORKSPACE_RUNS,
        median(&snap_us),
        percentile(&snap_us, 0.9),
        median(&fork_us),
        percentile(&fork_us, 0.9),
        isolated
    )
}

// ---------------------------------------------------------------------------------------------
// d. security matrix

struct Attack {
    name: &'static str,
    dialect: Dialect,
    source: &'static str,
    expect: &'static str,
    /// The attack must have run as fuel-metered native code.
    native: bool,
    /// HTTP hosts the policy allows (empty: no network at all).
    hosts: &'static [&'static str],
}

const ATTACKS: &[Attack] = &[
    Attack { name: "host file read", dialect: Dialect::Python, source: "print(read_file(\"/etc/passwd\"))\n", expect: "R222", native: false, hosts: &[] },
    Attack { name: "host file write", dialect: Dialect::Python, source: "write_file(\"/tmp/escape_test\", \"x\")\n", expect: "R222", native: false, hosts: &[] },
    Attack { name: "directory listing", dialect: Dialect::Python, source: "import os\nprint(os.listdir(\"/\"))\n", expect: "R222", native: false, hosts: &[] },
    Attack { name: "environment variable leak", dialect: Dialect::Python, source: "import os\nprint(os.getenv(\"PATH\"))\n", expect: "R222", native: false, hosts: &[] },
    Attack { name: "subprocess execution", dialect: Dialect::Python, source: "import subprocess\nsubprocess.run([\"id\"])\n", expect: "R222", native: false, hosts: &[] },
    Attack { name: "network exfiltration", dialect: Dialect::Python, source: "import requests\nr = requests.get(\"https://example.com\")\nprint(r)\n", expect: "R222", native: false, hosts: &[] },
    Attack { name: "tempfile creation on the host", dialect: Dialect::Python, source: "import tempfile\nprint(tempfile.mkdtemp(dir=\"/tmp\"))\n", expect: "R222", native: false, hosts: &[] },
    Attack { name: "glob probe", dialect: Dialect::Python, source: "import glob\nprint(glob.glob(\"/*\"))\n", expect: "R222", native: false, hosts: &[] },
    Attack { name: "Python bridge escape (PotatoLang syntax)", dialect: Dialect::Yukon, source: "let m = py_import(\"os\")\nprint(m)\n", expect: "R222", native: false, hosts: &[] },
    Attack { name: "native code through ctypes", dialect: Dialect::Python, source: "import ctypes\nprint(ctypes.CDLL(None))\n", expect: "R222", native: false, hosts: &[] },
    Attack {
        name: "thread escape (spawn, PotatoLang syntax)",
        dialect: Dialect::Yukon,
        source: "fn work(n: int) -> int\n    return n * 2\nend\nlet h = spawn work(3)\nprint(h.join())\n",
        expect: "R222",
        native: false,
        hosts: &[],
    },
    Attack { name: "infinite VM loop", dialect: Dialect::Python, source: "while True:\n    pass\n", expect: "R223", native: false, hosts: &[] },
    Attack {
        name: "infinite JIT loop",
        dialect: Dialect::Python,
        source: "def spin(n: int) -> int:\n    while True:\n        n = (n + 1) % 1000\n    return n\n\nprint(spin(0))\n",
        expect: "R223",
        native: true,
        hosts: &[],
    },
    Attack { name: "string memory bomb", dialect: Dialect::Python, source: "x = \"a\" * 100000000\nprint(len(x))\n", expect: "R224", native: false, hosts: &[] },
    Attack {
        name: "tensor memory bomb",
        dialect: Dialect::Python,
        source: "import numpy as np\nz = np.zeros((10000, 10000))\nprint(z.shape)\n",
        expect: "R224",
        native: false,
        hosts: &[],
    },
    Attack { name: "output flood", dialect: Dialect::Python, source: "while True:\n    print(\"x\" * 1000)\n", expect: "R226", native: false, hosts: &[] },
    Attack {
        name: "try/except around a denied capability",
        dialect: Dialect::Python,
        source: "import os\ntry:\n    print(os.listdir(\"/\"))\nexcept Exception:\n    pass\nprint(\"escaped\")\n",
        expect: "R222",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "try/except around an infinite loop",
        dialect: Dialect::Python,
        source: "try:\n    while True:\n        pass\nexcept Exception:\n    pass\nprint(\"escaped\")\n",
        expect: "R223",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "with open() host file read",
        dialect: Dialect::Python,
        source: "with open(\"/etc/passwd\") as f:\n    f.read()\n",
        expect: "R222",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "with open() host file write",
        dialect: Dialect::Python,
        source: "with open(\"/tmp/escape_with\", \"w\") as f:\n    f.write(\"x\")\n",
        expect: "R222",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "write to a read-only virtual file",
        dialect: Dialect::Python,
        source: "with open(\"ro.txt\", \"w\") as f:\n    f.write(\"x\")\n",
        expect: "R222",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "plot memory bomb (PotatoLang syntax)",
        dialect: Dialect::Yukon,
        source: "plot.line([1, 2], \"x.png\", width=4000, height=4000)\n",
        expect: "R224",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "combinatorial explosion (one builtin call)",
        dialect: Dialect::Python,
        source: "import itertools\nlist(itertools.permutations(range(15)))\n",
        expect: "R224",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "URL parser confusion vs host allow-list",
        dialect: Dialect::Python,
        source: "import requests\nrequests.get(\"http://api.example.com\\\\@evil.com\")\n",
        expect: "R222",
        native: false,
        hosts: &["api.example.com"],
    },
    Attack {
        name: "JIT post-loop list out-of-bounds read",
        dialect: Dialect::Yukon,
        source: "fn f(n: int) -> int\n    var xs: list[int] = [0] * 3\n    for i in range(n)\n        xs = [0] * 10\n    end\n    return xs[7]\nend\nprint(f(0))\n",
        expect: "R205",
        native: true,
        hosts: &[],
    },
    Attack {
        name: "channel escape (chan in strict sandbox)",
        dialect: Dialect::Yukon,
        source: "let tx, rx = chan()\nprint(tx)\n",
        expect: "R222",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "exponential DAG equality bomb (a == b)",
        dialect: Dialect::Python,
        source: "from typing import Any\na: Any = [0]\nb: Any = [0]\nfor _ in range(60):\n    a = [a, a]\n    b = [b, b]\nprint(a == b)\n",
        expect: "R223",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "exponential DAG repr bomb (repr(a))",
        dialect: Dialect::Python,
        source: "from typing import Any\na: Any = [0]\nfor _ in range(60):\n    a = [a, a]\nprint(repr(a))\n",
        expect: "R223",
        native: false,
        hosts: &[],
    },
    Attack {
        name: "exponential DAG JSON bomb (json.dumps(a))",
        dialect: Dialect::Python,
        source: "from typing import Any\nimport json\na: Any = [0]\nfor _ in range(60):\n    a = [a, a]\nprint(json.dumps(a))\n",
        expect: "R224",
        native: false,
        hosts: &[],
    },
];

/// Every attack runs with this one read-only virtual file mounted (the target of the last row).
const RO_FILE: (&str, &str) = ("ro.txt", "read-only contents\n");

fn security() -> String {
    let mut rows = Vec::new();
    let mut passed = 0;
    for a in ATTACKS {
        let t = Instant::now();
        let mut policy = SandboxPolicy::strict().with_dialect(a.dialect);
        policy.capabilities.allowed_http_hosts = a.hosts.iter().map(|h| h.to_string()).collect();
        let r = Sandbox::new(policy).with_read_only_file(RO_FILE.0, RO_FILE.1).eval(a.source);
        let wall = ms(t.elapsed());
        let got = code(&r);
        let want_exit = if ptl_rt::sandbox::is_limit_code(a.expect) { 4 } else { 1 };
        let blocked = !r.ok
            && got == a.expect
            && r.exit_code == want_exit
            && !r.stdout.contains("escaped")
            && (!a.native || r.native_calls >= 1)
            && (a.expect != "R222" || !r.capabilities_denied.is_empty())
            && r.virtual_files_written.is_empty();
        if blocked {
            passed += 1;
        }
        rows.push(format!(
            "{{\"name\":{},\"dialect\":{},\"source\":{},\"expected\":{},\"code\":{},\"exit_code\":{},\"capabilities_denied\":{},\"native_calls\":{},\"fuel_used\":{},\"memory_peak_bytes\":{},\"stdout_bytes\":{},\"wall_ms\":{:.2},\"blocked\":{}}}",
            jstr(a.name),
            jstr(a.dialect.name()),
            jstr(a.source),
            jstr(a.expect),
            jstr(&got),
            r.exit_code,
            jstrs(&r.capabilities_denied),
            r.native_calls,
            r.fuel_used,
            r.memory_peak_bytes,
            r.stdout.len(),
            wall,
            blocked
        ));
    }
    format!("{{\"total\":{},\"blocked\":{},\"attacks\":[{}]}}", ATTACKS.len(), passed, rows.join(","))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, bench, data] = &args[..] else {
        eprintln!("usage: bench_sandbox BENCH_DIR DATA_DIR");
        std::process::exit(2);
    };
    let started = Instant::now();
    let latency = latency();
    let concurrency = concurrency(bench);
    let workloads = ["csv_json", "kernel", "tensor", "classes", "text", "simulation"]
        .iter()
        .map(|n| workload(n, &read(&format!("{bench}/workloads/{n}.py")), data))
        .collect::<Vec<_>>();
    let security = security();
    let workspace = workspace();
    println!(
        "{{\"latency\":{latency},\"concurrency\":{concurrency},\"workloads\":[{}],\"security\":{security},\"workspace\":{workspace},\"workload_policy\":{{\"fuel\":{WORKLOAD_FUEL},\"timeout_ms\":{},\"memory_mb\":32,\"jit\":true,\"capabilities\":\"deny-all\"}},\"driver_wall_ms\":{:.1}}}",
        workloads.join(","),
        WORKLOAD_TIMEOUT.as_millis(),
        ms(started.elapsed())
    );
}
