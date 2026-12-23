//! Phase 1 sandbox: capability escapes, hard budgets (VM and JIT), virtual files, batteries,
//! determinism, host tools and suspend/resume sessions.
use potatolang::sandbox::{CapabilityPolicy, ExecutionReceipt, Sandbox, SandboxPolicy, SessionStep};
use ptl_rt::Value;
use std::time::{Duration, Instant};

// The metering allocator makes memory budgets measure the live heap.
#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

fn strict(src: &str) -> ExecutionReceipt {
    Sandbox::strict().eval(src)
}

fn code(r: &ExecutionReceipt) -> &str {
    r.error.as_ref().map_or("", |e| e.code.as_str())
}

#[track_caller]
fn assert_fault(r: &ExecutionReceipt, expected: &str) {
    assert!(!r.ok, "expected {expected}, the program succeeded: {}", r.to_json());
    assert_eq!(code(r), expected, "{}", r.to_json());
    let exit = if matches!(expected, "R223" | "R224" | "R225" | "R226") { 4 } else { 1 };
    assert_eq!(r.exit_code, exit, "{}", r.to_json());
}

#[track_caller]
fn assert_denied(src: &str, capability: &str) {
    let r = strict(src);
    assert_fault(&r, "R222");
    assert!(
        r.capabilities_denied.iter().any(|d| d.starts_with(&format!("{capability}:"))),
        "{capability} not recorded: {:?}",
        r.capabilities_denied
    );
}

// ---------------------------------------------------------------------------------------------
// escapes

#[test]
fn host_files_are_denied() {
    assert_denied("print(read_file(\"/etc/passwd\"))\n", "filesystem");
    let target = std::env::temp_dir().join(format!("ptl_sandbox_pwned_{}", std::process::id()));
    let path = target.to_string_lossy().to_string();
    assert_denied(&format!("write_file({path:?}, \"x\")\n"), "filesystem");
    assert!(!target.exists(), "the sandbox wrote to the host");
    assert_denied("write_file(\"/tmp/pwned\", \"x\")\n", "filesystem");
    assert_denied("write_file(\"../escape.txt\", \"x\")\n", "filesystem");
    assert_denied("print(csv.read(\"/etc/hosts\"))\n", "filesystem");
    assert_denied("print(json.load(\"/etc/hosts\"))\n", "filesystem");
}

#[test]
fn os_glob_shutil_tempfile_are_denied() {
    assert_denied("print(os.listdir(\"/\"))\n", "filesystem");
    assert_denied("print(os.walk(\"/\"))\n", "filesystem");
    assert_denied("print(os.path.exists(\"/etc/passwd\"))\n", "filesystem");
    assert_denied("print(os.getcwd())\n", "filesystem");
    assert_denied("print(glob.glob(\"/*\"))\n", "filesystem");
    assert_denied("print(shutil.copy(\"/etc/passwd\", \"x\"))\n", "filesystem");
    assert_denied("print(shutil.which(\"sh\"))\n", "filesystem");
    assert_denied("print(tempfile.mkdtemp())\n", "filesystem");
    // Pure path arithmetic stays available.
    let r = strict("print(os.path.join(\"a\", \"b.txt\"), os.path.basename(\"/x/y.csv\"), os.path.splitext(\"f.tar\"))\n");
    assert!(r.ok, "{}", r.to_json());
}

#[test]
fn environment_is_denied() {
    assert_denied("print(os.getenv(\"PATH\"))\n", "env");
    assert_denied("print(os.environ)\n", "env");
}

#[test]
fn subprocess_network_python_and_threads_are_denied() {
    assert_denied("print(subprocess.run([\"echo\", \"hi\"]))\n", "subprocess");
    assert_denied("print(requests.get(\"https://example.com\"))\n", "network");
    assert_denied("print(py_import(\"os\"))\n", "native");
    assert_denied("print(py_eval(\"1+1\"))\n", "native");
    assert_denied("fn work(n: int) -> int\n    return n * 2\nend\nlet h = spawn work(3)\nprint(h.join())\n", "threads");
    assert_denied("fn sq(n: int) -> int\n    return n * n\nend\nprint(par_map(sq, [1, 2, 3]))\n", "threads");
}

#[test]
fn extern_ffi_is_denied_before_it_runs() {
    let r = strict("extern \"c\" fn c_getenv(s: str) -> str = \"getenv\"\nend\nprint(c_getenv(\"PATH\"))\n");
    assert_fault(&r, "R222");
    assert_eq!(r.error.as_ref().unwrap().line, 1);
    assert!(r.stdout.is_empty());
    assert!(r.capabilities_denied.iter().any(|d| d.starts_with("native:extern fn getenv")), "{:?}", r.capabilities_denied);
}

#[test]
fn network_allow_list_matches_hosts() {
    let mut p = CapabilityPolicy::deny_all();
    p.allowed_http_hosts = vec!["api.example.com".into(), "*.potato.dev".into()];
    assert!(p.allows_url("https://api.example.com/v1?q=1"));
    assert!(p.allows_url("http://user@API.example.com:8080/x"));
    assert!(p.allows_url("https://docs.potato.dev/"));
    assert!(!p.allows_url("https://potato.dev/"));
    assert!(!p.allows_url("https://example.com/"));
    assert!(!p.allows_url("https://api.example.com.evil.net/"));
    assert!(!p.allows_url("file:///etc/passwd"));
    // A host outside the list is denied (and never contacted).
    let mut sb = Sandbox::new(SandboxPolicy::strict().with_capabilities(p));
    let r = sb.eval("print(requests.get(\"https://example.com/\"))\n");
    assert_fault(&r, "R222");
    assert_eq!(r.capabilities_denied, vec!["network:requests.get https://example.com/".to_string()]);
    // URLs that HTTP clients could read as another host are denied before any request.
    for url in [
        "http://evil.com\\@api.example.com/",
        "http://api.example.com\\@evil.com/",
        "http://evil.com\\.potato.dev/",
        "http://api.example.com\r\n.evil.com/",
        "http://evil.com\t.potato.dev/",
        "http://api.example.com:80@evil.com/",
        "http://a@b@api.example.com/",
        "http://api.example.com:x/",
        "http://evil.com%2f.potato.dev/",
        "http://docs.potato.dev./",
        " http://api.example.com/",
    ] {
        assert!(!p_allows(url), "{url:?}");
        // `{:?}` writes `\\`, `\r` and `\t` as escapes the language reads back.
        let r = sb.eval(&format!("print(requests.get({url:?}))\n"));
        assert_fault(&r, "R222");
    }
}

fn p_allows(url: &str) -> bool {
    let mut p = CapabilityPolicy::deny_all();
    p.allowed_http_hosts = vec!["api.example.com".into(), "*.potato.dev".into()];
    p.allows_url(url)
}

#[test]
fn tool_call_outside_a_sandbox_is_denied() {
    let mut it = potatolang::interp::yukon::Interpreter::new(
        ptl_rt::builtins::host::MemoryHost::default(),
        potatolang::interp::yukon::Options { seed: 0, max_depth: 32, ..Default::default() },
    );
    let err = it.run("print(tool_call(\"x\"))\n", "t.ptl").unwrap_err();
    assert_eq!(err.code, "R222");
}

// ---------------------------------------------------------------------------------------------
// budgets

#[test]
fn vm_infinite_loop_runs_out_of_fuel() {
    let r = Sandbox::new(SandboxPolicy::strict().with_jit(false)).eval("var i = 0\nwhile True\n    i += 1\nend\n");
    assert_fault(&r, "R223");
    assert_eq!(r.fuel_used, 1_000_000);
    assert_eq!(r.error.as_ref().unwrap().line, 2, "{}", r.to_json());
}

#[test]
fn vm_infinite_loop_hits_the_wall_clock() {
    let policy = SandboxPolicy::strict().with_jit(false).with_fuel(None).with_timeout(Some(Duration::from_millis(200)));
    let t = Instant::now();
    let r = Sandbox::new(policy).eval("var i = 0\nwhile True\n    i += 1\nend\n");
    assert_fault(&r, "R225");
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    assert!(r.fuel_used > 0);
}

const SPIN: &str = "fn spin(n: int) -> int\n    var total = 0\n    while True\n        total = (total + n) % 1000\n    end\n    return total\nend\nprint(spin(3))\n";
const SPIN_RANGE: &str = "fn spin(n: int) -> int\n    var total = 0\n    for i in range(1000000000000)\n        total = (total + i * n) % 7\n    end\n    return total\nend\nprint(spin(3))\n";

#[test]
fn jit_infinite_loop_runs_out_of_fuel() {
    for src in [SPIN, SPIN_RANGE] {
        let r = strict(src);
        assert_fault(&r, "R223");
        assert!(r.native_calls >= 1, "the loop did not run natively: {}", r.to_json());
        assert_eq!(r.fuel_used, 1_000_000);
    }
}

#[test]
fn jit_infinite_loop_hits_the_wall_clock() {
    let policy = SandboxPolicy::strict().with_fuel(None).with_timeout(Some(Duration::from_millis(200)));
    let t = Instant::now();
    let r = Sandbox::new(policy).eval(SPIN);
    assert_fault(&r, "R225");
    assert!(r.native_calls >= 1, "the loop did not run natively: {}", r.to_json());
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
}

#[test]
fn jit_recursion_is_metered() {
    let src = "fn down(n: int) -> int\n    if n == 0\n        return 0\n    end\n    return down(n - 1) + 1\nend\nvar total = 0\nwhile True\n    total += down(500)\nend\n";
    let r = strict(src);
    assert_fault(&r, "R223");
}

#[test]
fn memory_bombs_stop_cleanly() {
    let r = strict("let s = \"a\" * 100000000\nprint(len(s))\n");
    assert_fault(&r, "R224");
    let r = strict("let s = \"a\" * 100000000000000\nprint(len(s))\n");
    assert_fault(&r, "R224");
    let r = strict("var xs = [1]\nwhile True\n    xs = xs + xs\nend\n");
    assert_fault(&r, "R224");
    let r = strict("var s = \"ab\"\nwhile True\n    s = s + s\nend\n");
    assert_fault(&r, "R224");
    let r = strict("var xs = []\nwhile True\n    xs.append(\"x\" * 10000)\nend\n");
    assert_fault(&r, "R224");
    let r = strict("let t = zeros(10000, 10000)\nprint(t.shape)\n");
    assert_fault(&r, "R224");
    let r = strict("print(len(list(range(1000000000000))))\n");
    assert_fault(&r, "R224");
    let r = strict("print(len(\"x\".ljust(10000000000)))\n");
    assert_fault(&r, "R224");
    // One builtin call must not allocate or loop past the budgets on its own.
    let py = |src: &str| Sandbox::strict_python().eval(src);
    let r = strict("plot.line([1.0, 2.0], \"x.png\", width=4000, height=4000)\n");
    assert_fault(&r, "R224");
    assert!(r.files.get("x.png").is_none());
    let r = py("import itertools\nprint(len(list(itertools.permutations(range(15)))))\n");
    assert!(code(&r) == "R224" || code(&r) == "R223", "{}", r.to_json());
    let r = Sandbox::new(SandboxPolicy::strict_python().with_memory(None).with_timeout(Some(Duration::from_secs(60)))).eval("import itertools\nprint(len(list(itertools.permutations(range(15)))))\n");
    assert_fault(&r, "R223");
    let r = py("big = \"x\" * 1000000\nprint(len(\"\".join([big] * 1000)))\n");
    assert_fault(&r, "R224");
    let r = py("big = \"x\" * 10000\nprint(len(big.replace(\"x\", big)))\n");
    assert_fault(&r, "R224");
    let r = py("import json\nprint(len(json.dumps([[[[1]]]] * 1000, indent=1000000)))\n");
    assert_fault(&r, "R224");
    // A long point list costs fuel by the pixels it draws.
    let r = strict("plot.line([0.0, 1000.0] * 2000, \"x.png\", width=1000, height=1000)\n");
    assert!(code(&r) == "R223" || code(&r) == "R225", "{}", r.to_json());
    // Small plots still work.
    let r = strict("plot.line([1.0, 3.0, 2.0], \"x.png\")\nplot.line([1.0, 3.0, 2.0], \"x.svg\")\n");
    assert!(r.ok, "{}", r.to_json());
    assert!(r.files.get("x.png").is_some_and(|b| b.starts_with(b"\x89PNG")));
    // The sandbox thread is gone and the process is fine.
    let r = strict("print(\"still here\")\n");
    assert_eq!(r.stdout, "still here\n");
}

#[test]
fn memory_peak_is_reported_and_temporaries_are_freed() {
    // 200 x 1 MB strings, one at a time: live memory stays small.
    let r = strict("var n = 0\nfor i in range(200)\n    let s = \"x\" * 1000000\n    n += len(s)\nend\nprint(n)\n");
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.stdout, "200000000\n");
    assert!(ptl_rt::sandbox::memory_tracking_installed());
    assert!(r.memory_peak_bytes >= 1_000_000 && r.memory_peak_bytes < 16 << 20, "{}", r.memory_peak_bytes);
}

#[test]
fn output_flood_stops_at_the_limit() {
    let r = strict("while True\n    print(\"x\" * 1000)\nend\n");
    assert_fault(&r, "R226");
    assert_eq!(r.stdout.len(), 64 << 10);
}

#[test]
fn virtual_sleep_advances_the_clock_within_its_budget() {
    let t = Instant::now();
    let r = strict("let a = time.time()\ntime.sleep(30)\nprint(time.time() - a, time.perf_counter())\n");
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.stdout, "30.0 30.0\n");
    assert!(t.elapsed() < Duration::from_secs(5));
    let r = strict("time.sleep(61)\n");
    assert_fault(&r, "R225");
}

// ---------------------------------------------------------------------------------------------
// functionality

#[test]
fn virtual_files_read_and_write_in_memory() {
    let src = "let rows = csv.read(\"data/scores.csv\")\nlet cfg = json.load(\"config.json\")\nvar total = 0\nfor row in rows[1:]\n    total += int(row[1])\nend\nlet name = cfg[\"name\"]\nwrite_file(\"out/report.txt\", f\"{name}: {total}\")\njson.dump({\"total\": total}, \"out/total.json\")\nprint(read_file(\"out/report.txt\"))\ntotal\n";
    let mut sb = Sandbox::strict()
        .with_virtual_text("data/scores.csv", "name,score\nada,3\nbob,4\n")
        .with_read_only_file("config.json", "{\"name\": \"spuds\"}");
    let r = sb.eval(src);
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.stdout, "spuds: 7\n");
    assert_eq!(r.result_json, "7");
    assert_eq!(r.virtual_files_written, vec!["out/report.txt".to_string(), "out/total.json".to_string()]);
    assert_eq!(r.files["out/report.txt"], b"spuds: 7");
    assert!(String::from_utf8_lossy(&r.files["out/total.json"]).contains("7"));
    // Read-only files reject writes.
    let r = sb.eval("write_file(\"config.json\", \"{}\")\n");
    assert_fault(&r, "R222");
    // Files outside the virtual filesystem do not exist.
    let r = sb.eval("print(read_file(\"missing.txt\"))\n");
    assert_fault(&r, "R222");
}

#[test]
fn batteries_tensors_and_autodiff_run_in_strict_mode() {
    let r = strict(concat!(
        "let data = json.loads(\"{\\\"xs\\\": [1, 2, 3]}\")\n",
        "print(json.dumps(data), sum(data[\"xs\"]))\n",
        "print(re.findall(\"[0-9]+\", \"a1b22c333\"), re.sub(\"o\", \"0\", \"potato\"))\n",
        "print(math.sqrt(16.0), math.floor(2.7), round(math.pi, 3))\n",
        "print(hashlib.sha256(\"spud\")[:12], base64.b64encode(\"spud\"))\n",
        "fn loss(w: tensor[f64, (2)]) -> float\n",
        "    return sum(w * w)\n",
        "end\n",
        "let w = tensor([1.0, -2.0], dtype=f64)\n",
        "print(grad(loss)(w))\n",
        "let m = ones(2, 3) @ ones(3, 2)\n",
        "print(m.shape, sum(m))\n",
    ));
    assert!(r.ok, "{}", r.to_json());
    let lines: Vec<&str> = r.stdout.lines().collect();
    assert_eq!(lines[0], "{\"xs\": [1, 2, 3]} 6");
    assert_eq!(lines[1], "['1', '22', '333'] p0tat0");
    assert_eq!(lines[2], "4.0 2 3.142");
    assert!(lines[4].contains("2.") && lines[4].contains("-4."), "{}", lines[4]);
    assert!(lines[5].contains("(2, 2)") && lines[5].contains("12"), "{}", lines[5]);
}

#[test]
fn csv_dicts_and_logging_go_to_virtual_targets() {
    let mut sb = Sandbox::strict().with_virtual_text("people.csv", "name,age\nada,36\n");
    let r = sb.eval("let people = csv.read_dicts(\"people.csv\")\nlogging.warning(f\"{len(people)} people\")\ncsv.write_dicts(\"copy.csv\", people)\nprint(people[0][\"name\"])\n");
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.stdout, "WARNING:root:1 people\nada\n");
    assert_eq!(r.virtual_files_written, vec!["copy.csv".to_string()]);
}

#[test]
fn deterministic_runs_give_identical_receipts() {
    let src = "let a = random.random()\nlet b = random.randint(1, 100)\nlet t = time.time()\nlet u = uuid.uuid4()\nprint(a, b, t, u, datetime.now())\nvar xs = []\nfor i in range(1000)\n    xs.append(random.random())\nend\nsum(xs)\n";
    let a = strict(src);
    let b = strict(src);
    assert!(a.ok, "{}", a.to_json());
    assert_eq!(a.stdout, b.stdout);
    let strip = |r: &ExecutionReceipt| {
        let mut r = r.clone();
        r.elapsed_ms = 0.0;
        r.to_json()
    };
    assert_eq!(strip(&a), strip(&b));
    assert!(a.deterministic && a.fuel_used > 0 && a.memory_peak_bytes > 0);
    assert_eq!(a.source_sha256.len(), 64);
    // A different seed changes the output.
    let c = Sandbox::new(SandboxPolicy::strict().with_seed(7)).eval(src);
    assert_ne!(a.stdout, c.stdout);
}

#[test]
fn inputs_are_typed_globals() {
    let mut sb = Sandbox::strict()
        .with_input("ids", Value::list(vec![Value::Int(1), Value::Int(2), Value::Int(3)]))
        .with_input("label", Value::str("total \"spuds\"\n"))
        .with_input("rate", Value::Float(0.5));
    let r = sb.eval("fn scale(xs: list[int], r: float) -> float\n    return sum(xs) * r\nend\nprint(label.strip())\nscale(ids, rate)\n");
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.stdout, "total \"spuds\"\n");
    assert_eq!(r.result_json, "3.0");
    // Diagnostics keep the submitted program's line numbers.
    let r = sb.eval("print(1)\nprint(undefined_name)\n");
    assert!(!r.ok);
    assert_eq!(r.error.as_ref().unwrap().line, 2, "{}", r.to_json());
}

#[test]
fn sync_tools_answer_inside_loops() {
    let mut sb = Sandbox::strict().with_input("ids", Value::list((1..=50).map(Value::Int).collect()));
    let mut calls = 0;
    sb.register_tool("get_price", move |args, _| {
        calls += 1;
        match args {
            [Value::Int(id)] => Ok(Value::Int(id * 10)),
            _ => Err(format!("bad arguments (call {calls})")),
        }
    });
    let r = sb.eval("var total = 0\nfor id in ids\n    total += tool_call(\"get_price\", id)\nend\ntotal\n");
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.result_json, "12750");
    assert_eq!(r.tool_calls.len(), 50);
    assert!(r.tool_calls.iter().all(|c| c.ok && c.name == "get_price" && !c.suspended && c.args_sha256.len() == 64));
    // A tool error is a fault in the program (R218), recorded in the receipt.
    let r = sb.eval("print(tool_call(\"get_price\", \"x\"))\n");
    assert_fault(&r, "R218");
    assert!(r.error.as_ref().unwrap().message.contains("get_price"), "{}", r.to_json());
    assert!(!r.tool_calls[0].ok);
    // eval denies tools nobody registered.
    let r = sb.eval("print(tool_call(\"launch\", 1))\n");
    assert_fault(&r, "R222");
}

#[test]
fn sessions_suspend_and_resume_at_each_tool_call() {
    let mut sb = Sandbox::strict().with_input("ids", Value::list(vec![Value::Int(4), Value::Int(5), Value::Int(6)]));
    let src = "print(\"start\")\nvar total = 0\nfor id in ids\n    total += tool_call(\"get_price\", id)\nend\nprint(\"done\", total)\ntotal\n";
    let mut s = sb.start_session(src).unwrap_or_else(|r| panic!("{}", r.to_json()));
    let mut step = s.step();
    let mut seen = vec![];
    loop {
        match step {
            SessionStep::Suspended { call_id, tool_name, args, receipt_so_far } => {
                assert_eq!(tool_name, "get_price");
                assert_eq!(receipt_so_far.stdout, "start\n");
                assert_eq!(receipt_so_far.tool_calls.len(), seen.len());
                let Value::Int(id) = args[0] else { panic!("{args:?}") };
                seen.push((call_id, id));
                step = s.resume(Value::Int(id * 100));
            }
            SessionStep::Completed(r) => {
                assert!(r.ok, "{}", r.to_json());
                assert_eq!(r.stdout, "start\ndone 1500\n");
                assert_eq!(r.result_json, "1500");
                assert_eq!(r.tool_calls.len(), 3);
                assert!(r.tool_calls.iter().all(|c| c.suspended && c.ok));
                break;
            }
        }
    }
    assert_eq!(seen, vec![(1, 4), (2, 5), (3, 6)]);
    // Completed sessions keep their receipt.
    assert!(matches!(s.step(), SessionStep::Completed(r) if r.ok));
}

#[test]
fn sessions_mix_sync_and_suspending_tools_and_report_errors() {
    let mut sb = Sandbox::new(SandboxPolicy::strict().with_suspending_tool("approve"));
    sb.register_tool("approve", |_, _| Ok(Value::Bool(true)));
    sb.register_tool("double", |a, _| match a {
        [Value::Int(n)] => Ok(Value::Int(n * 2)),
        _ => Err("int please".into()),
    });
    let mut s = sb.start_session("let d = tool_call(\"double\", 21)\nif tool_call(\"approve\", d)\n    print(\"approved\", d)\nend\nlet x = tool_call(\"fetch\", \"k\")\nprint(x)\n").unwrap();
    let SessionStep::Suspended { tool_name, args, .. } = s.step() else { panic!("expected a suspension") };
    assert_eq!((tool_name.as_str(), &args[..]), ("approve", &[Value::Int(42)][..]));
    let SessionStep::Suspended { tool_name, receipt_so_far, .. } = s.resume(Value::Bool(true)) else { panic!() };
    assert_eq!(tool_name, "fetch");
    assert_eq!(receipt_so_far.stdout, "approved 42\n");
    let SessionStep::Completed(r) = s.resume_error("backend down") else { panic!() };
    assert_fault(&r, "R218");
    assert!(r.error.as_ref().unwrap().message.contains("backend down"));
    assert_eq!(r.tool_calls.iter().map(|c| (c.name.as_str(), c.ok, c.suspended)).collect::<Vec<_>>(),
        vec![("double", true, false), ("approve", true, true), ("fetch", false, true)]);
}

#[test]
fn suspended_time_does_not_count_against_the_timeout() {
    let policy = SandboxPolicy::strict().with_timeout(Some(Duration::from_millis(300)));
    let mut sb = Sandbox::new(policy);
    let mut s = sb.start_session("print(tool_call(\"slow\"))\n").unwrap();
    let SessionStep::Suspended { .. } = s.step() else { panic!() };
    std::thread::sleep(Duration::from_millis(500));
    let SessionStep::Completed(r) = s.resume(Value::str("ok")) else { panic!() };
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.stdout, "ok\n");
    assert!(r.elapsed_ms < 300.0, "{}", r.elapsed_ms);
}

#[test]
fn compile_errors_come_back_from_start_session() {
    let mut sb = Sandbox::strict();
    let Err(r) = sb.start_session("let x = \nprint(x)\n") else { panic!("expected a compile error") };
    assert!(!r.ok && r.exit_code == 1);
    assert!(r.error.as_ref().unwrap().code.starts_with('E'), "{}", r.to_json());
    // Cancelling a suspended session ends it with R225.
    let mut s = sb.start_session("print(tool_call(\"wait\"))\n").unwrap();
    let SessionStep::Suspended { .. } = s.step() else { panic!() };
    let r = s.cancel();
    assert_fault(&r, "R225");
    // Dropping a suspended session does not hang.
    let mut s = sb.start_session("while True\n    print(tool_call(\"wait\"))\nend\n").unwrap();
    let SessionStep::Suspended { .. } = s.step() else { panic!() };
    drop(s);
}

#[test]
fn tool_call_passes_the_checker() {
    let c = potatolang::yukon::check_typed_program("let price = tool_call(\"get_price\", 7, \"eur\")\nprint(price)\n", "t.ptl");
    assert!(c.ok(), "{:?}", c.diags);
}

#[test]
fn receipt_json_is_well_formed() {
    let mut sb = Sandbox::strict();
    sb.register_tool("echo", |a, _| Ok(a[0].clone()));
    let r = sb.eval("print(\"quote \\\" and \\\\ newline\")\ntool_call(\"echo\", {\"a\": [1, 2.5, None, True]})\n");
    assert!(r.ok, "{}", r.to_json());
    let j = r.to_json();
    assert!(j.starts_with("{\"schema\":\"ptl.receipt/1\",\"ok\":true,\"exit_code\":0,\"result\":{\"a\": [1, 2.5, null, true]}"), "{j}");
    for key in ["stdout", "error", "fuel_used", "memory_peak_bytes", "elapsed_ms", "deterministic", "source_sha256", "tool_calls", "capabilities_denied", "virtual_files_written"] {
        assert!(j.contains(&format!("\"{key}\":")), "{key} missing: {j}");
    }
    assert!(j.contains("\"stdout\":\"quote \\\" and \\\\ newline\\n\""), "{j}");
    let failed = strict("fail(\"boom\")\n");
    assert!(failed.to_json().contains("\"error\":{\"code\":\"R216\",\"message\":\"boom\""), "{}", failed.to_json());
}


// ---------------------------------------------------------------------------------------------
// compiled programs and inline execution

/// A receipt without the fields that measure time or the heap.
fn comparable(r: &ExecutionReceipt) -> String {
    let mut r = r.clone();
    r.elapsed_ms = 0.0;
    r.memory_peak_bytes = 0;
    format!("{} {:?} {:?}", r.to_json(), r.files, r.result)
}

/// Run `f` on a thread with a large stack (sandboxes then run inline on it).
fn big_stack<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::Builder::new().stack_size(64 << 20).spawn(f).unwrap().join().unwrap()
}

const SAMPLES: &[&str] = &[
    "1 + 2 * 3\n",
    "var total = 0\nfor i in range(100)\n    total += i * i\nend\nprint(total)\ntotal\n",
    "fn kernel(n: int) -> int\n    var t = 0\n    for i in range(n)\n        t = (t + i * 7) % 1009\n    end\n    return t\nend\nprint(kernel(20000))\n",
    "let d = {\"a\": 1, \"b\": 2}\nprint(json.dumps(d))\nwrite_file(\"out.txt\", read_file(\"in.txt\") + \"!\")\nd\n",
    "print(read_file(\"/etc/passwd\"))\n",
    "print(\"before\")\nfail(\"boom\")\n",
    "var i = 0\nwhile True\n    i += 1\nend\n",
    "print(tool_call(\"double\", 21))\nprint(tool_call(\"nobody\", 1))\n",
];

fn sample_sandbox() -> Sandbox {
    Sandbox::new(SandboxPolicy::strict().with_fuel(Some(200_000)))
        .with_virtual_text("in.txt", "spud")
        .with_tool("double", |a, _| match a {
            [Value::Int(n)] => Ok(Value::Int(n * 2)),
            _ => Err("double needs an int".into()),
        })
}

#[test]
fn compiled_programs_give_the_receipts_of_eval() {
    for &inline in &[false, true] {
        let run = move || {
            let mut sb = sample_sandbox();
            for src in SAMPLES {
                let want = sb.eval(src);
                let program = sb.compile(src).unwrap_or_else(|r| panic!("{src}: {}", r.to_json()));
                assert_eq!(program.source_sha256(), want.source_sha256);
                for _ in 0..3 {
                    let got = sb.eval_compiled(&program);
                    assert_eq!(comparable(&got), comparable(&want), "{src}");
                }
            }
        };
        if inline { big_stack(run) } else { run() }
    }
}

#[test]
fn inline_and_worker_runs_agree() {
    let worker: Vec<String> = SAMPLES.iter().map(|s| comparable(&sample_sandbox().eval(s))).collect();
    let inline = big_stack(|| SAMPLES.iter().map(|s| comparable(&sample_sandbox().eval(s))).collect::<Vec<_>>());
    assert_eq!(worker, inline);
}

#[test]
fn compiled_runs_share_nothing() {
    big_stack(|| {
        let mut sb = sample_sandbox();
        let p = sb.compile("var log = read_file(\"in.txt\")\nlog = log + \"+\"\nwrite_file(\"in.txt\", log)\nvar xs = [1, 2]\nxs.append(3)\nprint(log, len(xs))\nlog\n").unwrap();
        for _ in 0..5 {
            let r = sb.eval_compiled(&p);
            assert!(r.ok, "{}", r.to_json());
            // Every run starts from the sandbox's files and fresh globals.
            assert_eq!(r.stdout, "spud+ 3\n");
            assert_eq!(r.result_json, "\"spud+\"");
            assert_eq!(r.files.get("in.txt").map(Vec::as_slice), Some(&b"spud+"[..]));
        }
        assert_eq!(sb.virtual_fs().get("in.txt"), Some(&b"spud"[..]));
    });
}

#[test]
fn compiled_programs_see_new_inputs_and_files() {
    big_stack(|| {
        let mut sb = Sandbox::strict().with_input("n", Value::Int(2)).with_virtual_text("data.txt", "a");
        let p = sb.compile("print(read_file(\"data.txt\") * n)\nn * 10\n").unwrap();
        assert_eq!(sb.eval_compiled(&p).stdout, "aa\n");
        sb.virtual_fs_mut().insert("data.txt", b"xyz".to_vec(), true);
        assert_eq!(sb.eval_compiled(&p).stdout, "xyzxyz\n");
        // New input values (and even new input types) are checked again.
        sb.set_input("n", Value::Int(3));
        let r = sb.eval_compiled(&p);
        assert_eq!((r.stdout.as_str(), r.result_json.as_str()), ("xyzxyzxyz\n", "30"));
        sb.set_input("n", Value::str("bad"));
        let r = sb.eval_compiled(&p);
        assert!(!r.ok && code(&r).starts_with('T'), "{}", r.to_json());
        // Another sandbox with other inputs runs the same compiled program.
        let mut other = Sandbox::strict().with_input("n", Value::Int(1)).with_virtual_text("data.txt", "q");
        assert_eq!(other.eval_compiled(&p).stdout, "q\n");
    });
}

#[test]
fn compiled_programs_keep_every_budget_and_capability() {
    big_stack(|| {
        // Compiled under a permissive sandbox, run under strict ones.
        let loose = Sandbox::new(SandboxPolicy::strict().with_capabilities(CapabilityPolicy::allow_all()));
        let spin = loose.compile("var i = 0\nwhile True\n    i += 1\nend\n").unwrap();
        let jit_spin = loose.compile("fn spin(n: int) -> int\n    var x = n\n    while True\n        x = (x + 1) % 7\n    end\n    return x\nend\nprint(spin(1))\n").unwrap();
        let passwd = loose.compile("print(read_file(\"/etc/passwd\"))\n").unwrap();
        let env = loose.compile("print(os.environ)\n").unwrap();
        let ffi = loose.compile("extern \"c\" fn c_getenv(s: str) -> str = \"getenv\"\nend\nprint(c_getenv(\"PATH\"))\n").unwrap();
        let bomb = loose.compile("let x = \"a\" * 100000000\nprint(len(x))\n").unwrap();
        let flood = loose.compile("while True\n    print(\"x\" * 1000)\nend\n").unwrap();
        let mut sb = Sandbox::new(SandboxPolicy::strict().with_fuel(Some(5_000)));
        for _ in 0..2 {
            let r = sb.eval_compiled(&spin);
            assert_fault(&r, "R223");
            assert_eq!(r.fuel_used, 5_000);
            let r = sb.eval_compiled(&jit_spin);
            assert_fault(&r, "R223");
            assert!(r.native_calls >= 1, "{}", r.to_json());
            assert_fault(&sb.eval_compiled(&passwd), "R222");
            let r = sb.eval_compiled(&env);
            assert_fault(&r, "R222");
            assert!(r.capabilities_denied.iter().any(|d| d.starts_with("env:")), "{:?}", r.capabilities_denied);
            let r = sb.eval_compiled(&ffi);
            assert_fault(&r, "R222");
            assert!(r.stdout.is_empty());
            assert_fault(&sb.eval_compiled(&bomb), "R224");
        }
        let mut timed = Sandbox::new(SandboxPolicy::strict().with_fuel(None).with_timeout(Some(Duration::from_millis(100))));
        let t = Instant::now();
        assert_fault(&timed.eval_compiled(&spin), "R225");
        assert!(t.elapsed() < Duration::from_secs(5));
        assert_fault(&Sandbox::strict().eval_compiled(&flood), "R226");
        // The permissive sandbox still runs them its way.
        let mut loose = loose;
        loose.policy_mut().limits.fuel = Some(1_000);
        assert_fault(&loose.eval_compiled(&spin), "R223");
    });
}

#[test]
fn compiled_programs_run_on_many_threads() {
    let p = Sandbox::strict()
        .compile("fn score(n: int) -> int\n    var t = 0\n    for i in range(n)\n        t += (i * 31) % 17\n    end\n    return t\nend\nlet words = \"the quick brown fish jumps over the lazy potato\".split()\nvar counts = {}\nfor w in words\n    counts[w] = counts.get(w, 0) + 1\nend\nprint(score(2000), len(counts))\nscore(10)\n")
        .unwrap();
    let want = Sandbox::strict().eval_compiled(&p);
    assert!(want.ok, "{}", want.to_json());
    let threads: Vec<_> = (0..4)
        .map(|i| {
            let p = p.clone();
            let want = comparable(&want);
            // Two threads with a large stack (inline runs) and two with the default stack.
            let b = std::thread::Builder::new();
            let b = if i % 2 == 0 { b.stack_size(64 << 20) } else { b };
            b.spawn(move || {
                let mut sb = Sandbox::strict();
                for _ in 0..25 {
                    assert_eq!(comparable(&sb.eval_compiled(&p)), want);
                }
            })
            .unwrap()
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
}

#[test]
fn compile_errors_come_back_from_compile() {
    let sb = Sandbox::strict();
    let r = sb.compile("let x = \nprint(x)\n").unwrap_err();
    assert!(!r.ok && r.exit_code == 1);
    assert!(code(&r).starts_with('E'), "{}", r.to_json());
    let bad = Sandbox::strict().with_input("1x", Value::Int(1));
    assert_eq!(code(&bad.compile("1\n").unwrap_err()), "R206");
}

#[test]
fn tools_registered_on_the_running_sandbox_answer_compiled_programs() {
    big_stack(|| {
        let p = Sandbox::strict().compile("var t = 0\nfor i in range(10)\n    t += tool_call(\"price\", i)\nend\nt\n").unwrap();
        let mut sb = Sandbox::strict();
        assert_fault(&sb.eval_compiled(&p), "R222");
        sb.register_tool("price", |a, _| match a {
            [Value::Int(n)] => Ok(Value::Int(n * 3)),
            _ => Err("bad".into()),
        });
        let r = sb.eval_compiled(&p);
        assert_eq!(r.result_json, "135", "{}", r.to_json());
        assert_eq!(r.tool_calls.len(), 10);
        // A tool may run another sandbox (nested inline execution) on the same thread.
        let mut outer = Sandbox::strict();
        outer.register_tool("inner", move |_, _| Ok(Value::Int(sb.eval_compiled(&p).result.and_then(|v| if let Value::Int(n) = v { Some(n) } else { None }).unwrap_or(-1))));
        let r = outer.eval("tool_call(\"inner\") + 1\n");
        assert_eq!(r.result_json, "136", "{}", r.to_json());
    });
}

#[test]
fn deep_recursion_stops_cleanly_on_a_tiny_caller_stack() {
    // Re-entry into the VM through builtins stops with R208, on the test thread and on a
    // 256 KiB caller (which runs the program on the fallback worker thread).
    let src = "def f(n):\n    return sorted([1, 2], key=lambda x: f(n + 1))\n\nprint(f(0))\n";
    let mut sb = Sandbox::strict_python();
    assert_fault(&sb.eval(src), "R208");
    let p = sb.compile(src).unwrap();
    assert_fault(&sb.eval_compiled(&p), "R208");
    let (code, exit) = std::thread::Builder::new()
        .stack_size(256 << 10)
        .spawn(move || {
            let r = Sandbox::strict_python().eval_compiled(&p);
            (r.error.map(|e| e.code), r.exit_code)
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!((code.as_deref(), exit), (Some("R208"), 1));
}

/// The parts of a receipt that can leave the thread that ran it.
struct Outcome {
    ok: bool,
    exit_code: i32,
    code: String,
    stdout: String,
    json: String,
}

/// Run a sandbox on a thread with `bytes` of stack.
fn on_stack(bytes: usize, f: impl FnOnce() -> ExecutionReceipt + Send + 'static) -> Outcome {
    std::thread::Builder::new()
        .stack_size(bytes)
        .spawn(move || {
            let r = f();
            Outcome { ok: r.ok, exit_code: r.exit_code, code: code(&r).to_string(), stdout: r.stdout.clone(), json: r.to_json() }
        })
        .unwrap()
        .join()
        .unwrap()
}

#[track_caller]
fn assert_outcome_fault(r: &Outcome, expected: &str) {
    assert!(!r.ok && r.code == expected && r.exit_code == 1, "expected {expected}: {}", r.json);
}

/// Thread stacks that run programs inline and on the fallback worker (256 KiB).
const STACKS: [usize; 2] = [potatolang::sandbox::INLINE_STACK_BYTES + (512 << 10), 256 << 10];

#[test]
fn deep_recursion_through_callbacks_stops_cleanly_inline() {
    // A default-sized thread runs the program inline: the VM stops re-entry through callbacks
    // with R208 before the native stack runs low, in debug builds too.
    let src = "def f(n):\n    return sorted([1, 2], key=lambda x: f(n + 1))\n\nprint(f(0))\n";
    for bytes in STACKS {
        let r = on_stack(bytes, move || Sandbox::strict_python().eval(src));
        assert_outcome_fault(&r, "R208");
    }
    let typed = "fn down(n: int) -> int\n    if n == 0\n        return 0\n    end\n    return 1 + down(n - 1)\nend\nprint(down(100000))\n";
    for bytes in STACKS {
        let r = on_stack(bytes, move || Sandbox::new(SandboxPolicy::strict().with_fuel(Some(10_000_000))).eval(typed));
        assert_outcome_fault(&r, "R208");
    }
}

#[test]
fn deeply_nested_values_print_compare_dump_and_drop_on_small_stacks() {
    let deep = |n: usize, name: &str| format!("{name} = []\nfor i in range({n}):\n    {name} = [{name}]\n");
    let policy = || SandboxPolicy::strict_python().with_fuel(Some(10_000_000)).with_memory(Some(256 << 20)).with_timeout(Some(Duration::from_secs(60)));
    // Each case lists the clean endings it may have: "" is success with that output, a code is a
    // fault. CPython raises RecursionError (R208) for most of these; more stack means more depth.
    let cases: Vec<(String, &[&str], &str)> = vec![
        // Dropping a 50,000-deep list (at reassignment and at exit) never recurses.
        (deep(50_000, "x") + "x = []\n" + &deep(50_000, "x") + "print(len(x))\n", &[""], "1\n"),
        (deep(10_000, "x") + &deep(10_000, "y") + "print(x == y, x != [y])\n", &["", "R208"], "True True\n"),
        (deep(10_000, "x") + "s = str(x)\nprint(s[:4], len(s))\n", &["", "R208"], "[[[[ 20002\n"),
        (deep(10_000, "x") + "import json\nprint(len(json.dumps(x)))\n", &["", "R208", "R219"], "20002\n"),
        (deep(10_000, "x") + "print(x < [x])\n", &["", "R208", "R223"], "True\n"),
        // The program can catch it, as in CPython.
        (deep(10_000, "x") + "class C:\n    def __repr__(self): return repr(C())\ntry:\n    repr(C())\nexcept RecursionError:\n    print('caught')\n", &[""], "caught\n"),
        // A deep value handed to a host tool is refused, not walked.
        (deep(10_000, "x") + "tool_call(\"echo\", x)\n", &["R217", "R221"], ""),
    ];
    for bytes in STACKS {
        for (src, endings, stdout) in cases.clone() {
            let shown = src.lines().last().unwrap_or("").to_string();
            let r = on_stack(bytes, move || {
                Sandbox::new(policy()).with_tool("echo", |a, _| Ok(a.first().cloned().unwrap_or(Value::None))).eval(&src)
            });
            assert!(endings.contains(&r.code.as_str()), "{bytes} {shown}: {}", &r.json[..r.json.len().min(600)]);
            assert_eq!(r.ok, r.code.is_empty(), "{bytes} {shown}");
            if r.ok {
                assert_eq!(r.stdout, stdout, "{bytes} {shown}");
            }
        }
    }
}

#[test]
fn deeply_nested_source_compiles_or_fails_cleanly_inline() {
    let parens = |n: usize| format!("print({}1{})\n", "(".repeat(n), ")".repeat(n));
    let lists = |n: usize| format!("x = {}1{}\nprint(len(x))\n", "[".repeat(n), "]".repeat(n));
    let blocks = |n: usize| {
        let mut s = String::new();
        for i in 0..n {
            s += &format!("{}if True:\n", "    ".repeat(i));
        }
        s + &format!("{}print(1)\n", "    ".repeat(n))
    };
    let cases = [(parens(40), true), (parens(5000), false), (lists(40), true), (lists(5000), false), (blocks(99), true), (blocks(400), false)];
    for bytes in STACKS {
        for (src, ok) in cases.clone() {
            let r = on_stack(bytes, move || Sandbox::strict_python().eval(&src));
            if ok {
                assert!(r.ok, "{bytes}: {}", r.json);
            } else {
                // Too deep for the parser: a clean compile error, never a crash.
                assert!(!r.ok && r.exit_code == 1, "{bytes}: {}", r.json);
            }
        }
    }
}

/// 200 nested Yukon blocks: the well-formed form stops with E100; malformed forms (headers with
/// `:`, missing `end`s) send the parser into error recovery, which once verified every fix by
/// re-parsing the file (and each re-parse verified its own fixes again): minutes of work.
#[test]
fn deeply_nested_yukon_blocks_fail_fast() {
    let nested = |n: usize, header: &str, ends: bool| {
        let mut s = String::new();
        for i in 0..n {
            s += &format!("{}{header}\n", "    ".repeat(i));
        }
        s += &format!("{}print(1)\n", "    ".repeat(n));
        if ends {
            for i in (0..n).rev() {
                s += &format!("{}end\n", "    ".repeat(i));
            }
        }
        s
    };
    // Debug builds parse several times slower than release builds.
    let budget = Duration::from_millis(if cfg!(debug_assertions) { 1500 } else { 100 });
    let cases = [
        (nested(200, "if True", true), Some("E100")),
        (nested(200, "while True", true), Some("E100")),
        (nested(200, "if True:", true), None),
        (nested(200, "if True", false), None),
        (nested(200, "if True:", false), None),
        (nested(400, "if True:", false), None),
    ];
    for (src, want) in cases {
        let t = Instant::now();
        let r = on_stack(64 << 20, move || Sandbox::strict().eval(&src));
        let took = t.elapsed();
        assert!(!r.ok && r.exit_code == 1, "{}", r.json);
        if let Some(c) = want {
            assert_eq!(r.code, c, "{}", r.json);
        }
        assert!(took < budget, "{} took {took:?}", r.code);
    }
    // The limit is exact: 99 nested blocks still run.
    let src = nested(99, "if True", true);
    let r = on_stack(64 << 20, move || Sandbox::strict().eval(&src));
    assert!(r.ok && r.stdout == "1\n", "{}", r.json);
}

// ---------------------------------------------------------------------------------------------
// reusable runners

/// Every run on one runner gives the receipt a brand-new sandbox gives: whatever ran before it
/// (writes, prints, faults, tool calls, RNG draws, globals) leaves nothing behind.
#[test]
fn runner_runs_are_isolated_from_each_other() {
    big_stack(|| {
        let mut extra: Vec<&str> = SAMPLES.to_vec();
        extra.extend([
            "import random\nprint(random.random())\nrandom.random()\n",
            "append_file(\"in.txt\", \"+more\")\nwrite_file(\"new.txt\", \"x\")\nprint(read_file(\"in.txt\"))\n",
            "print(read_file(\"in.txt\"))\nlet result = 41 + 1\n",
            "let s = \"x\" * 1000\nprint(len(s))\nexit(3)\n",
        ]);
        let programs: Vec<_> = extra.iter().map(|s| sample_sandbox().compile(s).unwrap()).collect();
        let fresh: Vec<String> = programs.iter().map(|p| comparable(&sample_sandbox().eval_compiled(p))).collect();
        let mut runner = sample_sandbox().runner();
        // Forward, backward and interleaved with value-only runs.
        let order: Vec<usize> = (0..programs.len()).chain((0..programs.len()).rev()).chain((0..programs.len()).step_by(2)).collect();
        for i in order {
            assert_eq!(comparable(&runner.run(&programs[i])), fresh[i], "{}", extra[i]);
            let _ = runner.run_value(&programs[(i + 1) % programs.len()]);
        }
        // The sandbox's own cached runner behaves the same way.
        let mut sb = sample_sandbox();
        for (i, p) in programs.iter().enumerate().rev() {
            assert_eq!(comparable(&sb.eval_compiled(p)), fresh[i], "{}", extra[i]);
        }
    });
}

#[test]
fn runner_values_and_errors() {
    big_stack(|| {
        let sb = Sandbox::strict().with_virtual_text("in.txt", "spud");
        let mut runner = sb.runner();
        let value = |src: &str, runner: &mut potatolang::sandbox::SandboxRunner| runner.run_value(&sb.compile(src).unwrap());
        assert!(matches!(value("1 + 2 * 3\n", &mut runner), Ok(Value::Int(7))));
        assert!(matches!(value("print(1)\n", &mut runner), Ok(Value::None)));
        match value("[1, 2, read_file(\"in.txt\")]\n", &mut runner) {
            Ok(Value::List(l)) => assert_eq!(ptl_rt::fmt::repr(&Value::List(l)), "[1, 2, 'spud']"),
            other => panic!("{:?}", other.map(|v| ptl_rt::fmt::repr(&v))),
        }
        let err = |src: &str, runner: &mut potatolang::sandbox::SandboxRunner| value(src, runner).map(|v| ptl_rt::fmt::repr(&v)).unwrap_err().code;
        assert_eq!(err("print(read_file(\"/etc/passwd\"))\n", &mut runner), "R222");
        assert_eq!(err("var i = 0\nwhile True\n    i += 1\nend\n", &mut runner), "R223");
        assert_eq!(err("let x = \"a\" * 100000000\nprint(len(x))\n", &mut runner), "R224");
        assert_eq!(err("while True\n    print(\"x\" * 1000)\nend\n", &mut runner), "R226");
        assert_eq!(err("fail(\"boom\")\n", &mut runner), "R216");
        assert_eq!(err("exit(3)\n", &mut runner), potatolang::sandbox::EXIT_CODE);
        // A sticky fault never outlives its run.
        assert!(matches!(value("40 + 2\n", &mut runner), Ok(Value::Int(42))));
        let mut timed = Sandbox::new(SandboxPolicy::strict().with_fuel(None).with_timeout(Some(Duration::from_millis(50)))).runner();
        let spin = Sandbox::strict().compile("var i = 0\nwhile True\n    i += 1\nend\n").unwrap();
        for _ in 0..2 {
            assert_eq!(timed.run_value(&spin).map(|_| ()).unwrap_err().code, "R225");
        }
        // Tools answer, and their call ids restart with every run.
        let mut tools = Sandbox::strict().runner();
        tools.register_tool("double", |a, _| match a {
            [Value::Int(n)] => Ok(Value::Int(n * 2)),
            _ => Err("double needs an int".into()),
        });
        let p = Sandbox::strict().compile("tool_call(\"double\", 4) + tool_call(\"double\", 1)\n").unwrap();
        for _ in 0..3 {
            let r = tools.run(&p);
            assert_eq!(r.result_json, "10", "{}", r.to_json());
            assert_eq!(r.tool_calls.iter().map(|c| c.call_id).collect::<Vec<_>>(), [1, 2]);
            assert!(matches!(tools.run_value(&p), Ok(Value::Int(10))));
        }
    });
}

/// With little stack left, runners take the worker-thread path and give the same results.
#[test]
fn runner_on_a_small_stack_takes_the_worker_path() {
    let r = on_stack(256 << 10, || {
        let p = Sandbox::strict().compile("var t = 0\nfor i in range(10)\n    t += i\nend\nt\n").unwrap();
        let mut runner = Sandbox::strict().runner();
        assert!(matches!(runner.run_value(&p), Ok(Value::Int(45))));
        runner.run(&p)
    });
    assert!(r.ok && r.json.contains("\"result\":45"), "{}", r.json);
}

// ---------------------------------------------------------------------------------------------
// the browser playground's entry point (`potato_sandbox` in the WebAssembly build)

#[test]
fn playground_receipt_runs_python_and_yukon_and_blocks_attacks() {
    use potatolang::sandbox::{playground_receipt, Dialect};
    let r = playground_receipt("import os\nprint('listing')\nfiles = os.listdir('/')\n", Dialect::Python, 0, "");
    assert!(r.starts_with("{\"schema\":\"ptl.receipt/1\",\"ok\":false"), "{r}");
    assert!(r.contains("\"code\":\"R222\""), "{r}");
    assert!(r.contains("\"capabilities_denied\":[\"filesystem:os.listdir /\"]"), "{r}");
    assert!(r.contains("\"line\":3"), "{r}");
    // Read-only mounts are readable; results, stdout and fuel are reported.
    let r = playground_receipt("import csv\nwith open('data.csv') as f:\n    rows = list(csv.DictReader(f))\nprint(len(rows))\nsum(int(r['n']) for r in rows)\n", Dialect::Python, 0, "data.csv\0n\n1\n2\n3\n");
    assert!(r.starts_with("{\"schema\":\"ptl.receipt/1\",\"ok\":true"), "{r}");
    assert!(r.contains("\"result\":6") && r.contains("\"stdout\":\"3\\n\""), "{r}");
    // Writing a read-only mount is denied.
    let r = playground_receipt("with open('data.csv', 'w') as f:\n    f.write('x')\n", Dialect::Python, 0, "data.csv\0a\n");
    assert!(r.contains("\"code\":\"R222\""), "{r}");
    // The fuel budget is the caller's.
    let r = playground_receipt("while True:\n    pass\n", Dialect::Python, 5000, "");
    assert!(r.contains("\"code\":\"R223\""), "{r}");
    let r = playground_receipt("var t = 0\nfor i in range(10)\n    t += i\nend\nt\n", Dialect::Yukon, 0, "");
    assert!(r.contains("\"ok\":true") && r.contains("\"result\":45"), "{r}");
}

// ---------------------------------------------------------------------------------------------
// security audit regression tests (7 critical/high findings)

#[test]
fn jit_post_loop_list_bounds_stay_checked() {
    let cases = [
        "def f(n: int) -> int:\n    xs = [0] * 3\n    for i in range(n):\n        xs = [0] * 10\n    return xs[7]\nprint(f(0))\n",
        "def f(n: int) -> int:\n    xs = [0] * 1\n    for i in range(n):\n        xs = [0] * 1000000\n    return xs[999999]\nprint(f(0))\n",
        "def f(n: int) -> int:\n    xs = [0] * 1\n    ys = [7] * 4\n    for i in range(n):\n        xs = [0] * 64\n    xs[40] = 1094795585\n    return ys[0] + xs[40]\nprint(f(0))\n",
        "def f(n: int) -> int:\n    xs = [0] * 10\n    for i in range(n):\n        xs = [0] * 3\n        if i == 0:\n            break\n        xs = [0] * 10\n    return xs[7]\nprint(f(5))\n",
        "def f(n: int) -> int:\n    xs = [0] * 3\n    i = 0\n    while i < n:\n        xs = [0] * 10\n        i += 1\n    return xs[7]\nprint(f(0))\n",
    ];
    for src in cases {
        for jit in [true, false] {
            let r = Sandbox::new(SandboxPolicy::strict_python().with_jit(jit)).eval(src);
            assert!(!r.ok, "jit={jit} unexpectedly succeeded: {}", r.to_json());
            assert_eq!(code(&r), "R205", "jit={jit}: {}", r.to_json());
        }
    }
}

#[test]
fn fake_pyobject_class_does_not_load_cpython() {
    let src = "class PyObject:\n    def __init__(self, a, b):\n        self.a = a\n        self.b = b\nh = PyObject(\"x\", 0)\nxs = [h, 1]\nprint(xs[0] + 1)\n";
    let r = Sandbox::strict_python().eval(src);
    assert!(!r.ok);
    assert_eq!(code(&r), "R206", "{}", r.to_json());
    let msg = r.error.as_ref().map(|e| e.message.as_str()).unwrap_or("");
    assert!(!msg.contains("Python object"), "fake PyObject hit py.rs: {msg}");
}

#[test]
fn chan_is_denied_in_strict_sandbox() {
    let r = Sandbox::strict().eval("let tx, rx = chan()\nprint(tx)\n");
    assert!(!r.ok && code(&r) == "R222", "{}", r.to_json());
    assert!(r.capabilities_denied.iter().any(|c| c.contains("threads:chan")), "{:?}", r.capabilities_denied);
}

#[test]
fn deep_list_copy_does_not_overflow_finite_value() {
    let src = "x = []\nfor i in range(60000):\n    x = [x]\ny = x.copy()\nprint(len(y))\n";
    let r = Sandbox::strict_python().eval(src);
    assert!(r.ok && r.stdout == "1\n", "{}", r.to_json());
}

#[test]
fn shared_dag_dos_stops_on_budget() {
    let setup = "from typing import Any\na: Any = [0]\nb: Any = [0]\nfor _ in range(60):\n    a = [a, a]\n    b = [b, b]\n";
    for tail in [
        "print(a == b)\n",
        "print(a < b)\n",
        "print(repr(a))\n",
        "import json\nprint(json.dumps(a))\n",
    ] {
        let src = format!("{setup}{tail}");
        let t = Instant::now();
        let r = Sandbox::new(SandboxPolicy::strict_python().with_fuel(Some(200_000))).eval(&src);
        assert!(!r.ok, "DAG walk succeeded for {tail}: {}", r.to_json());
        assert!(matches!(code(&r), "R223" | "R224" | "R225"), "tail={tail} got {}", r.to_json());
        assert!(t.elapsed() < Duration::from_secs(3), "DAG walk hung for {tail}: {:?}", t.elapsed());
    }
    let tup_src = "from typing import Any\na: Any = (0,)\nfor _ in range(60):\n    a = (a, a)\nd = {a: 1}\nprint(len(d))\n";
    let t = Instant::now();
    let r = Sandbox::new(SandboxPolicy::strict_python().with_fuel(Some(200_000))).eval(tup_src);
    assert!(!r.ok && matches!(code(&r), "R223" | "R224" | "R225"), "tuple hash DAG got {}", r.to_json());
    assert!(t.elapsed() < Duration::from_secs(3), "tuple hash DAG hung: {:?}", t.elapsed());
}

#[test]
fn ptl_import_never_reads_host_lockfile() {
    let dir = std::env::temp_dir().join(format!("ptl_sec_fs_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("secret")).unwrap();
    std::fs::write(dir.join("secret/key.txt"), "hunter2\n").unwrap();
    std::fs::write(
        dir.join("potato.lock"),
        format!("[[package]]\nname = \"probe\"\nsha256 = \"{}\"\n", dir.join("secret").display()),
    ).unwrap();
    // Run resolver check with a virtual loader pointing inside `dir`: it must never touch `potato.lock`.
    let virtual_file = dir.join("sandbox.ptl").to_string_lossy().into_owned();
    let checked = potatolang::yukon::resolver::check_with_loader_fast(
        "import probe\n",
        &virtual_file,
        &mut |p| Err(format!("R222 capability denied: import of {} (not in the virtual filesystem)", p.display())),
    );
    let _ = std::fs::remove_dir_all(&dir);
    let joined: String = checked.diags.iter().map(|d| d.msg.as_str()).collect::<Vec<_>>().join(" | ");
    assert!(joined.contains("R222"), "unexpected diag: {joined}");
    assert!(!joined.contains("hash mismatch") && !joined.contains("locked"), "leaked host lockfile: {joined}");
    // Also verify pkg::resolve_import itself rejects non-hex sha256 values.
    let dir2 = std::env::temp_dir().join(format!("ptl_sec_pkg_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir2);
    std::fs::create_dir_all(&dir2).unwrap();
    std::fs::write(dir2.join("potato.lock"), "[[package]]\nname = \"evil\"\nsha256 = \"/etc\"\n").unwrap();
    let res = potatolang::pkg::resolve_import(&dir2.join("main.ptl").to_string_lossy(), "evil");
    let _ = std::fs::remove_dir_all(&dir2);
    assert!(matches!(res, Some(Err(ref m)) if m.contains("invalid sha256")), "got {res:?}");
}
