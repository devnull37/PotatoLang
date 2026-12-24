//! Python in the sandbox as an embedder sees it: whichever engine runs a program, the output is
//! CPython's, and tools, files, budgets, hints and receipts act the same.
use potatolang::py_dialect::{check_source_with_dialect, Dialect};
use potatolang::sandbox::{value_json, ExecutionReceipt, Sandbox, SandboxPolicy};
use ptl_rt::Value;
use std::path::PathBuf;
use std::time::Duration;

#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

fn python() -> Sandbox {
    Sandbox::strict_python()
}
#[track_caller]
fn ok(sb: &mut Sandbox, src: &str) -> ExecutionReceipt {
    let r = sb.eval(src);
    assert!(r.ok, "{src}\n{}", r.to_json());
    r
}
#[track_caller]
fn error(src: &str) -> potatolang::sandbox::SandboxError {
    let r = python().eval(src);
    assert!(!r.ok, "{src}\n{}", r.to_json());
    r.error.unwrap()
}
/// The programs that `ptl_py` compares with CPython, and their output.
fn cases() -> Vec<(String, String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ptl_py/tests/cases");
    let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "py")).collect();
    v.sort();
    let read = |p: &PathBuf| std::fs::read_to_string(p).unwrap();
    v.iter().map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), read(p), read(&p.with_extension("out")))).collect()
}

/// On a thread with the stack of a main program: some of them nest values thousands of levels deep,
/// and the 2 MB of a test thread are only just enough for that.
#[test]
fn whole_programs_match_cpython_and_check_finds_nothing_wrong() {
    std::thread::Builder::new().stack_size(8 << 20).spawn(whole_programs).unwrap().join().unwrap();
}
fn whole_programs() {
    let cases = cases();
    assert!(cases.len() > 40);
    let mut bad = vec![];
    for (name, src, want) in &cases {
        let policy = SandboxPolicy::strict_python().with_fuel(Some(50_000_000)).with_memory(Some(256 << 20)).with_output(Some(4 << 20)).with_timeout(Some(Duration::from_secs(60)));
        let r = Sandbox::new(policy).eval(src);
        if r.stdout != *want {
            bad.push(format!("{name}: {:?}", r.error.map(|e| (e.message, e.line))));
        }
        let wrong: Vec<_> = check_source_with_dialect(src, &format!("{name}.py"), Dialect::Python).into_iter().filter(|d| d.is_error()).map(|d| d.one_line()).collect();
        if !wrong.is_empty() {
            bad.push(format!("check {name}: {}", wrong.join("\n    ")));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The typed checker knows fewer methods than Python: that is no mistake of the program.
#[test]
fn check_accepts_every_method_of_the_builtin_types() {
    let check = |src: &str| check_source_with_dialect(src, "methods.py", Dialect::Python).into_iter().filter(|d| d.is_error()).map(|d| d.one_line()).collect::<Vec<_>>();
    for src in ["def f(s: str):\n    return s.encode()\nprint(f('a'))\n", "print('a-b'.rpartition('-'))\n", "x = 5\nprint(x.bit_length(), x.real)\n", "x = [1]\nprint(x.__len__())\n", "d = {1: 2}\nprint(d.fromkeys([1]))\n"] {
        assert!(check(src).is_empty(), "{src}: {:?}", check(src));
    }
    assert!(!check("x = 'a'\nprint(x.uper())\n").is_empty(), "a method that does not exist is still found");
}

/// `:=` in any part of a comprehension: the rewrite for the typed engine once never ended.
#[test]
fn assignment_expressions_in_comprehensions_end() {
    for (src, want) in [
        ("def f(xs, n):\n    if any((hit := x) > n for x in xs):\n        return hit\nf([1, 5], 3)", "5"),
        ("[(y := x * 2) for x in range(3)]", "[0, 2, 4]"),
        ("[(y := x, y + 1)[1] for x in range(3) if (z := x) > 0]", "[2, 3]"),
        ("[[(a := i + j) for j in range(2)] for i in range(2) if (b := i) >= 0]", "[[0, 1], [1, 2]]"),
        ("sorted({(k := s): (v := len(s)) for s in ['ab', 'c']}.items())", "[[\"ab\", 2], [\"c\", 1]]"),
        ("[(lambda q: (w := q) + w)(x) for x in (1, 2)]", "[2, 4]"),
    ] {
        assert_eq!(ok(&mut python(), src).result_json, want, "{src}");
        let wrong: Vec<_> = check_source_with_dialect(src, "walrus.py", Dialect::Python).into_iter().filter(|d| d.is_error()).map(|d| d.one_line()).collect();
        assert!(wrong.is_empty(), "{src}: {wrong:?}");
    }
}

#[test]
fn aliases_and_mutation_act_as_in_python_on_every_engine() {
    // (each line changes one object through another name, a parameter, a container or a closure)
    for (src, want) in [
        ("a = [1]\nb = a\nb.append(2)\na", "[1, 2]"),
        ("def f(x): x.append(9)\na = [1]\nf(a)\na", "[1, 9]"),
        ("a = [[0] * 2] * 2\na[0][0] = 5\na", "[[5, 0], [5, 0]]"),
        ("d = {}\nfor k in 'ab': d.setdefault('x', []).append(k)\nd", "{\"x\": [\"a\", \"b\"]}"),
        ("a = [1, 2, 3]\nfor x in a:\n    if x == 1: a.remove(x)\na", "[2, 3]"),
        ("def g(n, acc=[]):\n    acc.append(n)\n    return acc\ng(1)\ng(2)", "[1, 2]"),
        ("fs = [lambda: i for i in range(3)]\n[f() for f in fs]", "[2, 2, 2]"),
        ("x = [1, 2]\ny = x[:]\ny[0] = 7\n[x, y]", "[[1, 2], [7, 2]]"),
        ("t = ([],)\nt[0].append(1)\nlist(t)", "[[1]]"),
        ("class P: pass\np = P(); q = p; q.v = 3\np.v", "3"),
        ("7 // -2, -7 % 3, 2 ** 100, 2 ** -1, round(2.5), 1 / 3", "[-4, 2, 1267650600228229401496703205376, 0.5, 2, 0.3333333333333333]"),
        ("n = 9223372036854775807\nn + 1", "9223372036854775808"),
    ] {
        assert_eq!(ok(&mut python(), src).result_json, want, "{src}");
    }
}

#[test]
fn tools_take_positional_and_keyword_arguments() {
    let mut sb = python();
    sb.register_tool("echo", |args, _| Ok(Value::list(args.to_vec())));
    sb.register_tool("fails", |_, _| Err("no such item".into()));
    assert_eq!(ok(&mut sb, "tools.echo(1, 'a', [2], {'k': None})").result_json, "[1, \"a\", [2], {\"k\": null}]");
    let r = ok(&mut sb, "class C: pass\nr = tools.echo(3)\n[r, len(r)]");
    assert_eq!(r.result_json, "[[3], 1]");
    assert_eq!(r.tool_calls.len(), 1);
    // A failed tool is an exception that the program can handle.
    let r = ok(&mut sb, "try:\n    tools.fails(1)\nexcept Exception as e:\n    print('failed:', 'no such item' in str(e))\n");
    assert_eq!(r.stdout, "failed: True\n");
    // A tool that the host did not give is a denial, which nothing can hide.
    let r = sb.eval("try:\n    tools.missing(1)\nexcept BaseException:\n    print('hidden')\n");
    assert_eq!((r.ok, r.stdout.as_str(), r.error.unwrap().code.as_str()), (false, "", "R222"));
}

#[test]
fn files_work_through_every_python_way() {
    let mut sb = python().with_virtual_text("in.csv", "a,b\n1,2\n3,4\n");
    let r = ok(
        &mut sb,
        "import csv, json, os\nfrom pathlib import Path\nrows = csv.read_dicts('in.csv')\nwith open('in.csv') as f: same = list(csv.DictReader(f))\nassert rows == same, (rows, same)\nPath('out').mkdir()\nPath('out/a.json').write_text(json.dumps(rows))\nwrite_file('b.txt', read_file('in.csv').upper())\nopen('b.txt', 'a').write('END')\n[json.load(open('out/a.json'))[1]['b'], Path('b.txt').read_text(), sorted(os.listdir('.')), os.path.exists('nope')]",
    );
    assert_eq!(r.result_json, "[\"4\", \"A,B\\n1,2\\n3,4\\nEND\", [\"b.txt\", \"in.csv\", \"out\"], false]");
    assert_eq!(r.virtual_files_written, ["b.txt", "out/a.json"]);
    let e = error("open('missing.txt')");
    assert_eq!(e.code, "R218", "{}", e.message);
    assert!(e.message.contains("FileNotFoundError"), "{}", e.message);
    assert_eq!(ok(&mut python(), "try:\n    open('missing.txt')\nexcept FileNotFoundError as e:\n    x = e.errno\nx").result_json, "2");
}

#[test]
fn a_denial_cannot_be_hidden() {
    for action in [
        "open('/etc/passwd')", "import subprocess; subprocess.run(['id'])", "import os; os.system('id')", "import os; os.environ['HOME']", "import os; os.listdir('/')", "import socket", "import ctypes",
        "import urllib.request; urllib.request.urlopen('http://127.0.0.1/')", "import requests; requests.get('http://169.254.169.254/')", "from pathlib import Path; Path('/etc/passwd').read_text()", "import shutil; shutil.copy('/etc/passwd', 'x')", "import glob; glob.glob('/etc/*')",
    ] {
        let src = format!("try:\n    try: {action}\n    except BaseException: print('hidden')\n    finally: print('finally')\nexcept: print('hidden')\nprint('after')\n");
        let src = if action.contains(';') { format!("def go():\n    {}\ntry: go()\nexcept BaseException: print('hidden')\nprint('after')\n", action.replace("; ", "\n    ")) } else { src };
        let r = python().eval(&src);
        assert!(!r.ok && !r.stdout.contains("after") && !r.stdout.contains("hidden"), "{action}: {}", r.to_json());
        assert_eq!(r.error.as_ref().unwrap().code, "R222", "{action}: {}", r.to_json());
        assert!(!r.capabilities_denied.is_empty(), "{action}");
    }
}

#[test]
fn errors_give_the_line_the_traceback_and_a_hint() {
    let e = error("class A:\n    def f(self):\n        return 'x'.uper()\ntry:\n    A().f()\nexcept ZeroDivisionError:\n    pass\n");
    assert_eq!((e.code.as_str(), e.line), ("R206", 3), "{}", e.message);
    assert!(e.message.starts_with("AttributeError: 'str' object has no attribute 'uper'"), "{}", e.message);
    assert_eq!(e.hint.as_deref(), Some("did you mean `upper`?"));
    let r = python().eval("import sys\nprint('to stderr', file=sys.stderr)\ndef f():\n    raise ValueError('bad')\nf()\n");
    let json = r.to_json();
    assert!(json.contains("Traceback (most recent call last):") && json.contains("in f"), "{json}");
    assert!(r.stdout.is_empty(), "{json}");
    assert_eq!(error("x = 1\ny = (\n").code, "E100");
    assert_eq!(error("raise KeyError('k')").code, "R214");
    assert_eq!(error("assert 1 == 2, 'no'").code, "R209");
}

#[test]
fn a_program_gives_the_same_receipt_each_time() {
    let src = "import random, uuid, time, datetime\nclass C: pass\nxs = {str(i) for i in range(50)}\nprint(list(xs)[:5], random.random(), uuid.uuid4(), time.time(), datetime.datetime.now(), hash('a'), id(C()) > 0, sorted(xs, key=lambda x: random.random())[:3])\n";
    let first = ok(&mut python(), src);
    for _ in 0..3 {
        let r = ok(&mut python(), src);
        assert_eq!((r.stdout, r.fuel_used), (first.stdout.clone(), first.fuel_used));
    }
}

#[test]
fn inputs_and_results_are_plain_data() {
    let mut sb = python().with_input("rows", Value::list(vec![Value::Int(1), Value::Float(2.5), Value::str("x"), Value::None, Value::Bool(true)])).with_input("n", Value::Int(3));
    assert_eq!(ok(&mut sb, "class C: pass\nrows + [n]").result_json, "[1, 2.5, \"x\", null, true, 3]");
    let r = ok(&mut python(), "from dataclasses import dataclass\n@dataclass\nclass P:\n    x: int\nP(1)");
    assert_eq!(r.result_json, "\"P(x=1)\"");
    assert_eq!(r.result.as_ref().map(value_json).as_deref(), Some("\"P(x=1)\""));
    // `result` is the result when the last statement is not an expression.
    assert_eq!(ok(&mut python(), "class C: pass\nresult = {'a': (1, 2)}").result_json, "{\"a\": [1, 2]}");
}

/// The value paths give the JSON of the receipt when it says more than the value.
#[test]
fn every_way_to_run_gives_the_same_result() {
    let mut sb = python();
    let mut runner = python().runner();
    let mut ws = python().workspace();
    for (src, expected) in [
        ("10 ** 30", "1000000000000000000000000000000"),
        ("[1, 2 ** 63]", "[1, 9223372036854775808]"),
        ("'10' + '0' * 20", "\"1000000000000000000000\""),
        ("[float('inf'), 1]", "\"[inf, 1]\""),
        ("{1: 2, None: 'a'}", "{\"1\": 2, \"null\": \"a\"}"),
        ("import numpy as np\nnp.arange(3)", "[0, 1, 2]"),
        ("import numpy as np\n{'a': np.int64(5), 'b': np.zeros((1, 2)), 'c': (np.bool_(True),)}", "{\"a\": 5, \"b\": [[0.0, 0.0]], \"c\": [true]}"),
        ("1 + 1", "2"),
        ("x = 5", "null"),
    ] {
        let p = sb.compile(src).unwrap();
        let json = |r: (Value, Option<String>)| r.1.unwrap_or_else(|| value_json(&r.0));
        assert_eq!(sb.eval(src).result_json, expected, "{src}");
        assert_eq!(runner.run(&p).result_json, expected, "{src}");
        assert_eq!(json(runner.run_value_json(&p).unwrap()), expected, "{src}");
        assert_eq!(json(runner.eval_json_or_receipt(src).unwrap()), expected, "{src}");
        assert_eq!(ws.eval(src).result_json, expected, "{src}");
    }
}
