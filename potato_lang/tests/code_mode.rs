//! Phase 3: `potato sandbox`, `potato check --dialect` and the `potato code-mode` MCP server,
//! end to end through the real binary.
use ptl_rt::builtins::json::loads;
use ptl_rt::Value;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("code_mode");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn write(name: &str, text: &str) -> String {
    let p = scratch(name);
    std::fs::write(&p, text).unwrap();
    p.to_string_lossy().into_owned()
}

/// Run `potato ARGS` with `stdin`; returns (exit code, stdout, stderr).
fn potato(args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_potato"))
        .args(args)
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn potato");
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into(), String::from_utf8_lossy(&out.stderr).into())
}

fn json(text: &str) -> Value {
    loads(text.trim()).unwrap_or_else(|e| panic!("not JSON ({}): {text}", e.msg))
}

/// `v["a"]["b"]...` (None when a key is missing).
fn at(v: &Value, path: &[&str]) -> Value {
    path.iter().fold(v.clone(), |v, k| match &v {
        Value::Dict(d) => d.get(&Value::str(k)).ok().flatten().cloned().unwrap_or(Value::None),
        _ => Value::None,
    })
}

fn s(v: &Value) -> String {
    ptl_rt::fmt::str(v)
}

fn int(v: &Value) -> i64 {
    match v {
        Value::Int(n) => *n,
        other => panic!("expected an int, got {}", s(other)),
    }
}

fn error_code(receipt: &Value) -> String {
    s(&at(receipt, &["error", "code"]))
}

// ---------------------------------------------------------------------------------------------
// potato sandbox

#[test]
fn sandbox_eval_defaults_to_python_with_stdlib_and_numpy() {
    let code = "import json\nimport numpy as np\nrows = csv.loads(\"a,b\\n1,2\\n\")\nt = np.array([[1.0, 2.0], [3.0, 4.0]])\nprint(json.dumps({\"rows\": len(rows)}), np.sum(t), (t @ t).shape)\n";
    let (code, out, err) = potato(&["sandbox", "-e", code], "");
    assert_eq!((code, out.as_str()), (0, "{\"rows\": 2} 10.0 (2, 2)\n"), "{err}");
    // No output: the last expression is printed.
    let (code, out, _) = potato(&["sandbox", "-e", "sum([x * x for x in range(4)])"], "");
    assert_eq!((code, out.as_str()), (0, "14\n"));
    // `-` reads the program from stdin.
    let (code, out, _) = potato(&["sandbox", "-"], "print('from stdin')\n");
    assert_eq!((code, out.as_str()), (0, "from stdin\n"));
}

#[test]
fn sandbox_receipt_is_ptl_receipt_1() {
    let (code, out, err) = potato(&["sandbox", "-e", "total = 0\nfor i in range(10):\n    total += i\ntotal", "--receipt"], "");
    assert_eq!(code, 0, "{err}");
    let r = json(&out);
    assert_eq!(s(&at(&r, &["schema"])), "ptl.receipt/1");
    assert_eq!(at(&r, &["ok"]), Value::Bool(true));
    assert_eq!(int(&at(&r, &["result"])), 45);
    assert!(int(&at(&r, &["fuel_used"])) > 0, "{out}");
    for key in ["memory_peak_bytes", "elapsed_ms", "source_sha256", "tool_calls", "capabilities_denied", "native_calls"] {
        assert!(!at(&r, &[key]).is_none(), "missing {key}: {out}");
    }
    // --json is the same switch.
    let (_, out2, _) = potato(&["sandbox", "--json", "-e", "1 + 1"], "");
    assert_eq!(int(&at(&json(&out2), &["result"])), 2);
}

#[test]
fn sandbox_runs_python_and_yukon_files_by_extension() {
    let py = write("hello.py", "def greet(name: str) -> str:\n    return f\"hi {name}\"\n\nprint(greet(\"spud\"))\n");
    let (code, out, err) = potato(&["sandbox", &py], "");
    assert_eq!((code, out.as_str()), (0, "hi spud\n"), "{err}");
    let ptl = write("hello.ptl", "fn greet(name: str) -> str\n    return f\"hi {name}\"\nend\nprint(greet(\"spud\"))\n");
    let (code, out, err) = potato(&["sandbox", &ptl], "");
    assert_eq!((code, out.as_str()), (0, "hi spud\n"), "{err}");
    // --dialect overrides the extension.
    let (code, _, err) = potato(&["sandbox", "--dialect", "py", &ptl], "");
    assert_eq!(code, 1, "{err}");
    let (code, out, _) = potato(&["sandbox", "--dialect", "ptl", "-e", "let x = 2\nprint(x * 21)\n"], "");
    assert_eq!((code, out.as_str()), (0, "42\n"));
}

#[test]
fn sandbox_mounts_are_virtual_and_never_touch_the_host() {
    let original = "item,price\nspud,2\nyam,3\n";
    let host = write("prices.csv", original);
    let mount = format!("data/prices.csv={host}");
    let (code, out, err) = potato(&["sandbox", "--mount", &mount, "-e", "rows = csv.read(\"data/prices.csv\")\nprint(sum(int(r[1]) for r in rows[1:]))\n"], "");
    assert_eq!((code, out.as_str()), (0, "5\n"), "{err}");
    // A read-only mount rejects writes with R222.
    let (code, out, _) = potato(&["sandbox", "--mount", &mount, "--receipt", "-e", "write_file(\"data/prices.csv\", \"pwned\")\n"], "");
    let r = json(&out);
    assert_eq!((code, error_code(&r).as_str()), (1, "R222"), "{out}");
    // A writable mount changes only the in-memory copy.
    let (code, out, _) = potato(&["sandbox", "--mount-rw", &mount, "--receipt", "-e", "write_file(\"data/prices.csv\", \"changed\")\nread_file(\"data/prices.csv\")\n"], "");
    let r = json(&out);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s(&at(&r, &["result"])), "changed");
    assert_eq!(s(&at(&r, &["virtual_files_written"])), "['data/prices.csv']");
    assert_eq!(std::fs::read_to_string(&host).unwrap(), original, "the host file must never change");
    // Paths outside the virtual filesystem are not there at all.
    let (code, _, err) = potato(&["sandbox", "-e", &format!("print(read_file(\"{host}\"))\n")], "");
    assert_eq!(code, 1, "{err}");
}

#[test]
fn sandbox_inputs_are_typed_json() {
    let (code, out, err) = potato(
        &["sandbox", "--input", "ids=[1, 2, 3]", "--input", "cfg={\"scale\": 10}", "--input", "name=\"Ada\"", "-e", "print(name, sum(ids) * cfg[\"scale\"])\n"],
        "",
    );
    assert_eq!((code, out.as_str()), (0, "Ada 60\n"), "{err}");
    let (code, _, err) = potato(&["sandbox", "--input", "name=Ada", "-e", "print(name)"], "");
    assert_eq!(code, 2, "bare text is not JSON: {err}");
    assert!(err.contains("not JSON"), "{err}");
}

#[test]
fn sandbox_budgets_and_capabilities_set_the_exit_code() {
    let (code, out, _) = potato(&["sandbox", "--fuel", "1000", "--receipt", "-e", "while True:\n    pass\n"], "");
    let r = json(&out);
    assert_eq!((code, error_code(&r).as_str()), (4, "R223"), "{out}");
    assert_eq!(int(&at(&r, &["fuel_used"])), 1000);
    let (code, out, _) = potato(&["sandbox", "--memory-mb", "1", "--receipt", "-e", "x = \"a\" * 50000000\nprint(len(x))\n"], "");
    assert_eq!((code, error_code(&json(&out)).as_str()), (4, "R224"), "{out}");
    let (code, out, _) = potato(&["sandbox", "--output-kb", "1", "--receipt", "-e", "while True:\n    print(\"flood\" * 100)\n"], "");
    assert_eq!((code, error_code(&json(&out)).as_str()), (4, "R226"), "{out}");
    // Escapes: exit 1 and R222 in the receipt; a diagnostic on stderr in text mode.
    let (code, out, _) = potato(&["sandbox", "--receipt", "-e", "import os\nos.listdir(\"/\")\n"], "");
    let r = json(&out);
    assert_eq!((code, error_code(&r).as_str()), (1, "R222"), "{out}");
    assert!(s(&at(&r, &["capabilities_denied"])).contains("filesystem:"), "{out}");
    let (code, out, err) = potato(&["sandbox", "-e", "import os\nos.listdir(\"/\")\n"], "");
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.starts_with("<eval>:2:1: R222 capability denied"), "{err}");
    // Network stays denied unless the host is allowed.
    let (code, out, _) = potato(&["sandbox", "--receipt", "-e", "import requests\nrequests.get(\"https://example.com\")\n"], "");
    assert_eq!((code, error_code(&json(&out)).as_str()), (1, "R222"), "{out}");
    // Bad usage is exit 2.
    assert_eq!(potato(&["sandbox", "--fuel", "lots", "-e", "1"], "").0, 2);
    assert_eq!(potato(&["sandbox"], "").0, 2);
    let (code, out, _) = potato(&["sandbox", "--help"], "");
    assert_eq!(code, 0);
    assert!(out.contains("--mount VPATH=HOST"), "{out}");
}

// ---------------------------------------------------------------------------------------------
// potato check --dialect

#[test]
fn check_picks_the_python_dialect_for_py_files() {
    let py = write("agent.py", "def add(a: int, b: int) -> int:\n    return a + b\n\n\nprint(add(1, \"two\"))\n");
    let (code, out, _) = potato(&["check", &py, "--json"], "");
    assert_eq!(code, 1, "{out}");
    let r = json(&out);
    assert_eq!(at(&r, &["ok"]), Value::Bool(false));
    assert!(out.contains(&format!("\"at\":\"{py}:5:")), "the error is on Python line 5: {out}");
    let bad = write("syntax.py", "x = 1\nif x\n    print(x)\n");
    let (code, out, _) = potato(&["check", &bad, "--json"], "");
    assert_eq!(code, 1);
    assert!(out.contains(&format!("\"at\":\"{bad}:2:")), "{out}");
    let good = write("good.py", "items = []\nif not items:\n    items.append(1)\nprint(items)\n");
    let (code, out, _) = potato(&["check", &good, "--json"], "");
    assert_eq!(code, 0, "{out}");
    // Yukon files are checked exactly as before; --dialect forces either side.
    let ptl = write("immutable.ptl", "let x = 1\nx = 2\n");
    let (code, out, _) = potato(&["check", &ptl, "--json"], "");
    assert_eq!(code, 1);
    assert!(out.contains("\"code\":\"E107\""), "{out}");
    let (code, out, _) = potato(&["check", &good, "--dialect", "ptl", "--json"], "");
    assert_eq!(code, 1, "{out}");
    let (code, _, _) = potato(&["check", &good, "--dialect", "cobol"], "");
    assert_eq!(code, 2);
}

// ---------------------------------------------------------------------------------------------
// potato code-mode

/// A stdio MCP session: write requests, close stdin, collect the replies by id.
fn mcp(args: &[&str], calls: &[(&str, &str)]) -> Vec<Value> {
    let mut lines = vec![
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#.to_string(),
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_string(),
    ];
    for (i, (method, params)) in calls.iter().enumerate() {
        lines.push(format!(r#"{{"jsonrpc":"2.0","id":{},"method":"{method}","params":{params}}}"#, i + 1));
    }
    let mut full = vec!["code-mode"];
    full.extend_from_slice(args);
    let (code, out, err) = potato(&full, &(lines.join("\n") + "\n"));
    assert_eq!(code, 0, "{err}");
    let replies: Vec<Value> = out.lines().map(json).collect();
    assert_eq!(replies.len(), calls.len() + 1, "one reply per request, none for the notification: {out}");
    for (i, r) in replies.iter().enumerate() {
        assert_eq!(int(&at(r, &["id"])), i as i64, "{out}");
    }
    replies
}

fn call(name: &str, arguments: &str) -> (&'static str, String) {
    ("tools/call", format!(r#"{{"name":"{name}","arguments":{arguments}}}"#))
}

/// The structured result of a `tools/call` reply, after checking `content` mirrors it.
fn tool_result(reply: &Value) -> (Value, bool) {
    let result = at(reply, &["result"]);
    let structured = at(&result, &["structuredContent"]);
    let Value::List(content) = at(&result, &["content"]) else { panic!("no content: {}", s(reply)) };
    let text = s(&at(&content.get(0).unwrap().clone(), &["text"]));
    assert_eq!(json(&text), structured);
    (structured, at(&result, &["isError"]) == Value::Bool(true))
}

const MANIFEST: &str = r#"{"tools": [
  {"name": "lookup_item", "description": "Look up an item by id", "kind": "static",
   "responses": {"42": {"name": "Yukon Gold", "price": 3.5}, "7": {"name": "Russet", "price": 1.25}}},
  {"name": "fetch_api", "description": "GET an allow-listed endpoint", "kind": "http_get",
   "url_template": "https://api.example.com/items/{id}", "allowed_hosts": ["api.example.com"]}
]}"#;

#[test]
fn code_mode_serves_three_compact_tools() {
    let manifest = write("manifest.json", MANIFEST);
    let calls: Vec<(&str, String)> = vec![
        ("tools/list", "{}".into()),
        call("sandbox_info", "{}"),
        call("check_code", r#"{"code":"total = 0\nfor x in [1, 2]:\n    total += x\nprint(total)\n"}"#),
        call("check_code", r#"{"code":"def f(a: int) -> int:\n    return a\n\nf(\"x\")\n"}"#),
        call("check_code", r#"{"code":"let x = 1\nx = 2\n","dialect":"ptl"}"#),
        call(
            "run_code",
            r#"{"code":"import numpy as np\nrows = csv.read(\"data/sales.csv\")[1:]\nt = np.array([float(r[1]) for r in rows])\n{\"total\": float(np.sum(t)) * scale, \"n\": len(rows)}\n","files":{"data/sales.csv":"day,amount\nmon,1.5\ntue,2.5\n"},"inputs":{"scale":2}}"#,
        ),
        call("run_code", r#"{"code":"import subprocess\nsubprocess.run([\"id\"])\n"}"#),
        call("run_code", r#"{"code":"while True:\n    pass\n","fuel":1000000000000}"#),
        call("run_code", r#"{"code":"while True:\n    pass\n","fuel":500}"#),
        call("run_code", r#"{"code":"total = 0.0\nfor i in [42, 7, 42]:\n    total += tools.lookup_item(i)[\"price\"]\ntotal\n"}"#),
        call("run_code", r#"{"code":"print(1)","fuel":"lots"}"#),
        call("run_code", r#"{"code":"x = 1","shell":"rm -rf /"}"#),
        ("tools/call", r#"{"name":"run_shell","arguments":{}}"#.into()),
    ];
    let calls: Vec<(&str, &str)> = calls.iter().map(|(m, p)| (*m, p.as_str())).collect();
    let r = mcp(&["--fuel", "20000", "--tools-manifest", &manifest], &calls);

    let init = at(&r[0], &["result"]);
    assert_eq!(s(&at(&init, &["protocolVersion"])), "2025-11-25");
    assert_eq!(s(&at(&init, &["serverInfo", "name"])), "potato-code-mode");

    let Value::List(tools) = at(&r[1], &["result", "tools"]) else { panic!("no tools") };
    let names: Vec<String> = tools.iter().map(|t| s(&at(t, &["name"]))).collect();
    assert_eq!(names, ["run_code", "check_code", "sandbox_info"]);
    let listing = s(&r[1]).len();
    assert!(listing < 2000, "the tool catalog must stay small ({listing} bytes)");
    assert!(s(&at(&tools.get(0).unwrap().clone(), &["description"])).contains("tools.lookup_item"));

    let (info, err) = tool_result(&r[2]);
    assert!(!err);
    assert_eq!(s(&at(&info, &["schema"])), "ptl.code-mode-info/1");
    assert_eq!(int(&at(&info, &["limits", "fuel"])), 20000);
    assert_eq!(s(&at(&info, &["dialects"])), "['py', 'ptl']");
    assert!(s(&at(&info, &["modules"])).contains("'numpy'"));
    assert_eq!(at(&info, &["capabilities", "subprocess"]), Value::Bool(false));
    assert!(s(&at(&info, &["tools"])).contains("Look up an item by id"));

    let (ok, _) = tool_result(&r[3]);
    assert_eq!(at(&ok, &["ok"]), Value::Bool(true), "{}", s(&ok));
    let (bad, err) = tool_result(&r[4]);
    assert!(!err, "a check that finds errors is still a successful call");
    assert_eq!(at(&bad, &["ok"]), Value::Bool(false));
    let Value::List(diags) = at(&bad, &["diagnostics"]) else { panic!() };
    let d = diags.get(0).unwrap().clone();
    assert_eq!((int(&at(&d, &["line"])), s(&at(&d, &["severity"])).as_str()), (4, "error"), "{}", s(&bad));
    let (ptl, _) = tool_result(&r[5]);
    assert!(s(&ptl).contains("E107"), "{}", s(&ptl));
    assert!(s(&ptl).contains("change `let x` to `var x`"), "fixes are included: {}", s(&ptl));

    let (run, err) = tool_result(&r[6]);
    assert!(!err, "{}", s(&run));
    assert_eq!(s(&at(&run, &["schema"])), "ptl.receipt/1");
    assert_eq!(at(&run, &["ok"]), Value::Bool(true));
    assert_eq!(s(&at(&run, &["result"])), "{'total': 8.0, 'n': 2}");

    let (escape, err) = tool_result(&r[7]);
    assert!(err);
    assert_eq!(error_code(&escape), "R222");
    assert!(s(&at(&escape, &["capabilities_denied"])).contains("subprocess:"));

    // Asking for more fuel than the server allows gets the server maximum, not more.
    let (greedy, err) = tool_result(&r[8]);
    assert!(err);
    assert_eq!(error_code(&greedy), "R223");
    assert_eq!(int(&at(&greedy, &["fuel_used"])), 20000);
    assert_eq!(int(&at(&greedy, &["limits", "fuel"])), 20000);
    // Asking for less is honoured.
    let (modest, _) = tool_result(&r[9]);
    assert_eq!((error_code(&modest).as_str(), int(&at(&modest, &["fuel_used"]))), ("R223", 500));

    let (looked_up, err) = tool_result(&r[10]);
    assert!(!err, "{}", s(&looked_up));
    assert_eq!(s(&at(&looked_up, &["result"])), "8.25");
    let Value::List(calls) = at(&looked_up, &["tool_calls"]) else { panic!() };
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|c| s(&at(c, &["name"])) == "lookup_item" && at(c, &["ok"]) == Value::Bool(true)));

    // Invalid arguments are tool errors; unknown tools are protocol errors.
    let (bad_type, err) = tool_result(&r[11]);
    assert!(err && s(&bad_type).contains("fuel"), "{}", s(&bad_type));
    let (extra, err) = tool_result(&r[12]);
    assert!(err && s(&extra).contains("unknown argument `shell`"), "{}", s(&extra));
    assert_eq!(int(&at(&r[13], &["error", "code"])), -32602);
}

#[test]
fn code_mode_requires_the_lifecycle_and_negotiates_versions() {
    let lines = [
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#,
        r#"not json"#,
    ];
    let (code, out, err) = potato(&["code-mode"], &(lines.join("\n") + "\n"));
    assert_eq!(code, 0, "{err}");
    let r: Vec<Value> = out.lines().map(json).collect();
    assert_eq!(int(&at(&r[0], &["error", "code"])), -32000);
    assert_eq!(s(&at(&r[1], &["result", "protocolVersion"])), "2025-11-25");
    assert_eq!(s(&at(&r[2], &["result"])), "{}");
    assert_eq!(int(&at(&r[3], &["error", "code"])), -32700);
}

#[test]
fn code_mode_validates_manifests_strictly() {
    for (manifest, expect) in [
        (r#"{"tools":[{"name":"x","description":"d","kind":"shell","command":"id"}]}"#, "unknown kind `shell`"),
        (r#"{"tools":[{"name":"x","description":"d","kind":"static"}]}"#, "responses"),
        (r#"{"tools":[{"name":"x y","description":"d","kind":"echo"}]}"#, "identifier"),
        (r#"{"tools":[{"name":"x","description":"d","kind":"echo","extra":1}]}"#, "unknown key `extra`"),
        (r#"{"tools":[{"name":"x","description":"d","kind":"http_get","url_template":"https://evil.example/{id}","allowed_hosts":["api.example.com"]}]}"#, "not in allowed_hosts"),
        (r#"{"tools":[{"name":"x","description":"d","kind":"http_get","url_template":"https://{host}/x","allowed_hosts":["api.example.com"]}]}"#, "placeholders only after the host"),
        (r#"{"tools":[{"name":"x","description":"d","kind":"echo"},{"name":"x","description":"d","kind":"echo"}]}"#, "duplicate"),
        (r#"{"tools":[],"exec":true}"#, "unknown manifest key"),
    ] {
        let path = write("bad-manifest.json", manifest);
        let (code, _, err) = potato(&["code-mode", "--tools-manifest", &path], "");
        assert_eq!(code, 2, "{manifest}");
        assert!(err.contains(expect), "{manifest}: {err}");
    }
}

/// A one-shot local HTTP server (offline): answers each request with the next canned reply.
fn http_server(replies: Vec<String>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let mut seen = vec![];
        for reply in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            seen.push(request.lines().next().unwrap_or("").to_string());
            stream.write_all(reply.as_bytes()).unwrap();
        }
        seen
    });
    (port, handle)
}

#[test]
fn code_mode_http_get_tools_encode_arguments_and_refuse_redirects() {
    let body = r#"{"id": "a b/c", "stock": 12}"#;
    let ok = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let redirect = "HTTP/1.1 302 Found\r\nLocation: http://evil.invalid/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string();
    let (port, server) = http_server(vec![ok, redirect]);
    let manifest = write(
        "http-manifest.json",
        &format!(r#"{{"tools":[{{"name":"item","description":"GET one item","kind":"http_get","url_template":"http://127.0.0.1:{port}/items/{{id}}?v=1","allowed_hosts":["127.0.0.1"],"timeout_ms":5000}}]}}"#),
    );
    let calls = [
        call("run_code", r#"{"code":"tools.item(\"a b/c\")[\"stock\"]"}"#),
        call("run_code", r#"{"code":"tools.item(\"x\")"}"#),
        call("run_code", r#"{"code":"tools.item(\"..\")"}"#),
    ];
    let calls: Vec<(&str, &str)> = calls.iter().map(|(m, p)| (*m, p.as_str())).collect();
    let r = mcp(&["--tools-manifest", &manifest], &calls);
    let (got, err) = tool_result(&r[1]);
    assert!(!err, "{}", s(&got));
    assert_eq!(int(&at(&got, &["result"])), 12);
    let (redirected, err) = tool_result(&r[2]);
    assert!(err);
    assert!(s(&at(&redirected, &["error", "message"])).contains("HTTP 302"), "{}", s(&redirected));
    let (dots, err) = tool_result(&r[3]);
    assert!(err && s(&dots).contains("cannot be `..`"), "{}", s(&dots));
    let seen = server.join().unwrap();
    assert_eq!(seen, ["GET /items/a%20b%2Fc?v=1 HTTP/1.1", "GET /items/x?v=1 HTTP/1.1"]);
}

#[test]
fn help_lists_the_new_commands() {
    let (code, out, _) = potato(&["--help"], "");
    assert_eq!(code, 0);
    assert!(out.contains("potato sandbox") && out.contains("potato code-mode") && out.contains("--dialect"), "{out}");
    let (code, out, _) = potato(&["code-mode", "--help"], "");
    assert_eq!(code, 0);
    assert!(out.contains("--tools-manifest"), "{out}");
}
