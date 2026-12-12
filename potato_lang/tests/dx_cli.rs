//! DX integration tests: interactive REPL, `.py` run/test, `-e`/`eval`, `bench`,
//! per-subcommand `--help`, `fmt` on `.py`, TTY diagnostics, LSP dialect/signatureHelp/rename,
//! and modernized `bench/speed/*.ptl`.

use potatolang::error::diag::{Diag, Fix, SourceMap, Span};
use potatolang::lsp::Server;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn potato() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_potato"));
    c.env("NO_COLOR", "1");
    c
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("potato_dx_cli_{}_{}", tag, std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[test]
fn inline_eval_and_python_dialect_run_and_test() {
    // potato -e CODE
    let out = potato().args(["-e", "1 + 2 * 3"]).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "7");

    // potato eval --ptl
    let out = potato().args(["eval", "--ptl", "let x = 21\nx * 2"]).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42");

    // potato run foo.py and potato foo.py and potato run foo.py --json --stats
    let dir = temp_dir("py_run");
    let py_file = dir.join("hello.py");
    std::fs::write(
        &py_file,
        "def square(n):\n    return n * n\nxs = [square(i) for i in range(5)]\nprint(sum(xs))\n",
    )
    .unwrap();

    let out = potato().args(["run", py_file.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "30");

    let out = potato().arg(py_file.to_str().unwrap()).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "30");

    let out = potato().args(["run", py_file.to_str().unwrap(), "--tier", "vm", "--stats"]).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "30");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("stats:") && stderr.contains("dialect=py"), "stderr: {stderr}");

    let out = potato().args(["run", py_file.to_str().unwrap(), "--json"]).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"exit\":0") && stdout.contains("\"stdout\":\"30\\n\""), "stdout: {stdout}");

    // potato test test_math.py
    let py_test = dir.join("test_math.py");
    std::fs::write(
        &py_test,
        "def add(a, b):\n    return a + b\n\ndef test_add():\n    assert add(2, 3) == 5\n\ndef test_mul():\n    assert 3 * 4 == 12\n",
    )
    .unwrap();
    let out = potato().args(["test", py_test.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "stdout: {}\nstderr: {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("2 passed, 0 failed"), "stdout: {stdout}");
}

#[test]
fn interactive_repl_and_json_repl_coexist() {
    let dir = temp_dir("repl");
    let script = dir.join("helper.py");
    std::fs::write(&script, "def triple(n):\n    return n * 3\n").unwrap();

    // Interactive REPL (piped non-TTY mode): Python mode, multi-line def, colon commands, Yukon toggle.
    let repl_input = format!(
        "x = 10\nx + 5\n:type x\n:type [1, 2, 3]\n:vars\n:snapshot s1\nx = 99\n:restore s1\nx\n:load {}\ntriple(4)\n:time sum(range(20))\n:dialect ptl\nfn inc(n: int) -> int\n    return n + 1\nend\ninc(41)\n:jit off\n:jit\n:fuel 50000\n:fuel\n:reset\n:vars\n:quit\n",
        script.display()
    );
    let mut child = potato()
        .arg("repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(repl_input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("15\n"), "missing 15: {stdout}");
    assert!(stdout.contains("int\n"), "missing :type int: {stdout}");
    assert!(stdout.contains("list[int]\n"), "missing :type list[int]: {stdout}");
    assert!(stdout.contains("x = 10"), "missing :vars x=10: {stdout}");
    assert!(stdout.contains("10\n"), "missing restored x=10: {stdout}");
    assert!(stdout.contains("12\n"), "missing triple(4)=12: {stdout}");
    assert!(stdout.contains("190\n") && stdout.contains("time:"), "missing :time output: {stdout}");
    assert!(stdout.contains("42\n"), "missing Yukon inc(41)=42: {stdout}");
    assert!(stdout.contains("jit: off"), "missing :jit off: {stdout}");
    assert!(stdout.contains("fuel: 50000"), "missing :fuel: {stdout}");
    assert!(stdout.contains("No variables or definitions yet."), "missing :reset: {stdout}");

    // Machine JSON-lines REPL still routes cleanly with --json.
    let mut child = potato()
        .args(["repl", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"{\"id\":1,\"eval\":\"1 + 2\"}\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"ok\":true") && stdout.contains("\"value\":\"3\""), "stdout: {stdout}");
}

#[test]
fn bench_fmt_and_subcommand_help() {
    let dir = temp_dir("bench_fmt");
    let py_file = dir.join("calc.py");
    let orig = "total = 0\nfor i in range(100):\n    total += i\nprint(total)\n";
    std::fs::write(&py_file, orig).unwrap();

    // potato bench --json
    let out = potato()
        .args(["bench", py_file.to_str().unwrap(), "--runs", "3", "--warmup", "1", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"compile_ms\":") && stdout.contains("\"compute_median_ms\":"), "stdout: {stdout}");

    // potato fmt on .py leaves file unchanged with friendly message
    let out = potato().args(["fmt", py_file.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("Python (.py) files are left unchanged"), "stderr: {stderr}");
    assert_eq!(std::fs::read_to_string(&py_file).unwrap(), orig);

    // Per-subcommand --help
    for sub in ["run", "test", "check", "fmt", "repl", "eval", "bench", "sandbox"] {
        let out = potato().args([sub, "--help"]).output().unwrap();
        assert!(out.status.success(), "{sub} --help failed: {}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("Usage:"), "{sub} --help missing Usage: {stdout}");
    }

    // --profile on run points cleanly to `potato profile`
    let ptl_file = dir.join("p.ptl");
    std::fs::write(&ptl_file, "print(1)\n").unwrap();
    let out = potato().args(["run", ptl_file.to_str().unwrap(), "--profile"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("potato profile"), "stderr: {stderr}");
}

#[test]
fn tty_diagnostics_format_and_synthesized_hint() {
    let src = "let total = 10\nprint(totl)\n";
    let sources = SourceMap::single("demo.ptl", src);
    let diag = Diag::new("E123", "unknown name `totl`")
        .at(Span::on_line("demo.ptl", 2, 7, 11))
        .fix(Fix::machine("E123.did-you-mean", "use `total`").edit(Span::on_line("demo.ptl", 2, 7, 11), "total"))
        .with_source(src);

    let plain = diag.render_tty(&sources, false);
    assert!(plain.contains("error[E123]: unknown name `totl`"), "{plain}");
    assert!(plain.contains("--> demo.ptl:2:7"), "{plain}");
    assert!(plain.contains("^^^^"), "{plain}");
    assert!(plain.contains("= hint: did you mean `total`?"), "{plain}");

    let colored = diag.render_tty(&sources, true);
    assert!(colored.contains("\x1b[1;31merror[E123]"), "{colored}");
    assert!(colored.contains("\x1b[36mdemo.ptl:2:7"), "{colored}");
    assert!(colored.contains("\x1b[32m= hint:"), "{colored}");
}

#[test]
fn lsp_python_dialect_signature_help_references_and_rename() {
    let mut server = Server::new();
    let init_replies = server.handle(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    assert!(init_replies[0].contains("signatureHelpProvider"), "{}", init_replies[0]);
    assert!(init_replies[0].contains("referencesProvider"), "{}", init_replies[0]);
    assert!(init_replies[0].contains("renameProvider"), "{}", init_replies[0]);

    // 1. Python file gets zero false Yukon parse errors, plus hover/completion/symbols/signatureHelp.
    let py_uri = "file:///tmp/demo_lsp.py";
    let py_src = "def add(a: int, b: int) -> int:\n    return a + b\nx = add(1, 2)\n";
    let open_py = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{py_uri}","languageId":"python","version":1,"text":{}}}}}}}"#,
        potatolang::error::json_str(py_src)
    );
    let notifs = server.handle(&open_py);
    assert!(notifs.iter().any(|m| m.contains("\"diagnostics\":[]")), "py diagnostics: {notifs:?}");

    let hover_py = format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{{"textDocument":{{"uri":"{py_uri}"}},"position":{{"line":2,"character":0}}}}}}"#
    );
    let hr = server.handle(&hover_py);
    assert!(hr[0].contains("x: int"), "py hover: {}", hr[0]);

    let sig_py = format!(
        r#"{{"jsonrpc":"2.0","id":3,"method":"textDocument/signatureHelp","params":{{"textDocument":{{"uri":"{py_uri}"}},"position":{{"line":2,"character":11}}}}}}"#
    );
    let sr = server.handle(&sig_py);
    assert!(sr[0].contains("def add(a: int, b: int) -> int") && sr[0].contains("\"activeParameter\":1"), "py sigHelp: {}", sr[0]);

    let fmt_py = format!(
        r#"{{"jsonrpc":"2.0","id":4,"method":"textDocument/formatting","params":{{"textDocument":{{"uri":"{py_uri}"}},"options":{{"tabSize":4,"insertSpaces":true}}}}}}"#
    );
    assert!(server.handle(&fmt_py)[0].contains("\"result\":[]"));

    // 2. Yukon file: signatureHelp, references, rename.
    let ptl_uri = "file:///tmp/demo_lsp.ptl";
    let ptl_src = "fn double(n: int) -> int\n    return n * 2\nend\nlet v = double(5)\nprint(v)\n";
    let open_ptl = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{ptl_uri}","languageId":"potatolang","version":1,"text":{}}}}}}}"#,
        potatolang::error::json_str(ptl_src)
    );
    let _ = server.handle(&open_ptl);

    let refs_req = format!(
        r#"{{"jsonrpc":"2.0","id":5,"method":"textDocument/references","params":{{"textDocument":{{"uri":"{ptl_uri}"}},"position":{{"line":3,"character":4}},"context":{{"includeDeclaration":true}}}}}}"#
    );
    let rr = server.handle(&refs_req);
    assert!(rr[0].contains("\"line\":3") && rr[0].contains("\"line\":4"), "refs: {}", rr[0]);

    let rename_req = format!(
        r#"{{"jsonrpc":"2.0","id":6,"method":"textDocument/rename","params":{{"textDocument":{{"uri":"{ptl_uri}"}},"position":{{"line":3,"character":4}},"newName":"val"}}}}"#
    );
    let rn = server.handle(&rename_req);
    assert!(rn[0].contains("\"newText\":\"val\"") && rn[0].contains("\"line\":3") && rn[0].contains("\"line\":4"), "rename: {}", rn[0]);
}

#[test]
fn modernized_speed_benchmarks_check_cleanly() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../bench/speed");
    for name in ["fib.ptl", "lists.ptl", "loops.ptl", "strings.ptl"] {
        let p = root.join(name);
        let src = std::fs::read_to_string(&p).unwrap();
        let checked = potatolang::yukon::check_typed_program(&src, p.to_str().unwrap());
        let errs: Vec<_> = checked.diags.iter().filter(|d| d.is_error()).map(|d| d.one_line()).collect();
        assert!(errs.is_empty(), "{name} had check errors: {errs:?}");
    }
    let fib = root.join("fib.ptl");
    let out = potato().args(["run", fib.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "fib.ptl failed: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "832040");
}
