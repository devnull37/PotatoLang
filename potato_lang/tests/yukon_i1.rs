//! I1: Python interop. Tests that need Python skip (pass) when libpython or numpy is missing.
//! Set PTL_PYTHON_LIB / VIRTUAL_ENV to point them at an install.
use potatolang::{vm::yukon, yukon::check_program};
use ptl_rt::builtins::{host::MemoryHost, Runtime};
use ptl_rt::{py, Tensor, Value};
use std::process::Command;

fn run(source: &str) -> (String, Result<i32, String>) {
    let checked = check_program(source, "i1.ptl");
    let program = yukon::compile(&checked, source, "i1.ptl").map_err(|d| d.one_line()).unwrap();
    let mut vm = ptl_vm::Vm::new(&program);
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let result = vm.run(&mut rt).map_err(|e| yukon::diagnostic(e, source).one_line());
    (rt.host.output, result)
}

macro_rules! need_python {
    () => {
        if !py::available() {
            eprintln!("skipped: no libpython (set PTL_PYTHON_LIB)");
            return;
        }
    };
}
macro_rules! need_numpy {
    () => {
        need_python!();
        if !py::numpy_available() {
            eprintln!("skipped: no numpy (set VIRTUAL_ENV)");
            return;
        }
    };
}

#[test]
fn modules_calls_and_scalar_conversion() {
    need_python!();
    let src = "import py \"math\" as m\nimport py \"json\"\nprint(m.sqrt(16.0), m.floor(2.5), m.pi)\nprint(json.dumps({\"a\": [1, 2.5, None, True, \"x\"]}))\nprint(json.loads(\"{\\\"k\\\": [1, {\\\"y\\\": 2}]}\"))\n";
    assert_eq!(run(src), ("4.0 2 3.141592653589793\n{\"a\": [1, 2.5, null, true, \"x\"]}\n{'k': [1, {'y': 2}]}\n".into(), Ok(0)));
}

#[test]
fn builtins_module_keywords_tuples_sets_and_py_eval() {
    need_python!();
    let src = "let b = py_import(\"builtins\")\nprint(b.sorted([3, 1, 2], reverse=True), b.len((1, 2, 3)), b.sorted({3, 1, 2}))\nlet f = py_eval(\"lambda x, y=2: x * y\")\nprint(f(4), f(4, y=5))\nprint(b.divmod(7, 2), b.abs(-2.5), b.str(None))\nlet o = b.object()\nprint(b.len([o, o]))\n";
    let (out, r) = run(src);
    assert_eq!(r, Ok(0));
    assert_eq!(out, "[3, 2, 1] 3 [1, 2, 3]\n8 20\n(3, 1) 2.5 None\n2\n");
}

#[test]
fn objects_stay_handles_and_support_attrs_index_slice_len_iter() {
    need_python!();
    let src = "let fr = py_import(\"fractions\").Fraction(3, 6)\nprint(fr.numerator, fr.denominator, fr.limit_denominator(10).denominator)\nlet r = py_eval(\"range(10)\")\nprint(r[2], len(r[1:4]), len(r))\nvar t = 0\nfor x in r\n    t += x\nend\nprint(t)\nprint(fr)\n";
    let (out, r) = run(src);
    assert_eq!(r, Ok(0), "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(&lines[..3], ["1 2 2", "2 3 10", "45"]);
    assert!(lines[3].starts_with("PyObject(type='Fraction'"), "{out}");
}

#[test]
fn python_exceptions_are_p902_faults_with_traceback_hint() {
    need_python!();
    let (_, r) = run("import py \"math\" as m\nprint(m.sqrt(-1.0))\n");
    let e = r.unwrap_err();
    assert!(e.contains("P902") && e.contains("ValueError"), "{e}");
    let (_, r) = run("let f = py_eval(\"lambda: 1 / 0\")\nf()\n");
    let e = r.unwrap_err();
    assert!(e.contains("P902") && e.contains("ZeroDivisionError"), "{e}");
    let (_, r) = run("import py \"no_such_module_ptl_i1\" as n\nprint(n)\n");
    assert!(r.unwrap_err().contains("P901"));
    // A record cannot cross.
    let (_, r) = run("type P(x: int)\nlet b = py_import(\"builtins\")\nprint(b.len(P(1)))\n");
    assert!(r.unwrap_err().contains("P903"));
    let (_, r) = run("let b = py_import(\"builtins\")\nprint(b.int(\"123456789012345678901234567890\"))\n");
    assert!(r.unwrap_err().contains("P903"));
}

#[test]
fn json_diagnostic_for_a_python_fault() {
    need_python!();
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ptl_i1_json");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("e.ptl");
    std::fs::write(&file, "import py \"math\" as m\nprint(m.sqrt(-1.0))\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_potato")).args(["run", file.to_str().unwrap(), "--json"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\"code\":\"P902\"") && text.contains("\"sev\":\"error\"") && text.contains("ValueError"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_libpython_is_p900() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ptl_i1_nolib");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("e.ptl");
    std::fs::write(&file, "import py \"math\" as m\nprint(m.pi)\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_potato"))
        .args(["run", file.to_str().unwrap()])
        .env("PTL_PYTHON_LIB", "/nonexistent/libpython3.x.so")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && text.contains("P900") && text.contains("PTL_PYTHON_LIB"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_cli_runs_python_programs_on_every_default_tier() {
    need_python!();
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ptl_i1_cli");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("hot.ptl");
    // A hot, typed loop plus Python calls: the native tier must hand the py calls to the VM.
    std::fs::write(&file, "import py \"math\" as m\nfn work(n: int) -> int\n    var t = 0\n    for i in range(n)\n        t += i % 7\n    end\n    return t\nend\nvar s = 0\nfor k in range(300)\n    s += work(2000)\nend\nprint(s, m.sqrt(float(s)))\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_potato")).args(["run", file.to_str().unwrap()]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && text.starts_with("1798500 1341.08"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn numpy_arrays_become_tensors_and_tensors_share_memory() {
    need_numpy!();
    let src = "import py \"numpy\" as np\nlet a = np.arange(6).reshape(2, 3)\nprint(a, a.dtype)\nlet t = ones(2, 3)\nprint(np.sum(t), np.mean(t), np.dot(np.array([1.0, 2.0]), np.array([3.0, 4.0])))\nprint(np.add(t, t))\nprint(np.zeros((2, 2)))\nprint(np.linalg.norm(t), np.pi, np.ones((3, 3))[1:, :].shape)\nlet tr = np.arange(6.0).reshape(2, 3).T\nprint(tr)\nprint(np.arange(3) > 0)\n";
    let (out, r) = run(src);
    assert_eq!(r, Ok(0), "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "tensor([[0, 1, 2], [3, 4, 5]], i64) i64");
    assert_eq!(lines[1], "6.0 1.0 11.0");
    assert_eq!(lines[2], "tensor([[2.0, 2.0, 2.0], [2.0, 2.0, 2.0]], f32)");
    assert_eq!(lines[3], "tensor([[0.0, 0.0], [0.0, 0.0]], f64)");
    assert_eq!(lines[4], "2.4494898319244385 3.141592653589793 (2, 3)");
    assert_eq!(lines[5], "tensor([[0.0, 3.0], [1.0, 4.0], [2.0, 5.0]], f64)");
    assert_eq!(lines[6], "tensor([False, True, True], bool)");
}

#[test]
fn tensor_to_numpy_is_zero_copy_readonly_and_keeps_storage_alive() {
    need_numpy!();
    let t = Tensor::new(ptl_tensor::Tensor::from_vec((0..12).map(|x| x as f32).collect::<Vec<_>>(), &[3, 4]).unwrap());
    let ptr = t.raw().desc().data as i64;
    let probe = py::eval("lambda a: (a.__array_interface__['data'][0], a.flags.writeable, a.flags.owndata, a.shape, a.strides, str(a.dtype))").unwrap();
    let r = py::call(&probe, &[Value::Tensor(t.clone())], &[]).unwrap();
    let Value::Tuple(r) = r else { panic!("{r:?}") };
    let r = r.as_slice();
    assert_eq!(r[0], Value::Int(ptr), "the array must point at the tensor storage");
    assert_eq!((r[1].clone(), r[2].clone()), (Value::Bool(false), Value::Bool(false)));
    assert_eq!(r[3], Value::tuple(vec![Value::Int(3), Value::Int(4)]));
    assert_eq!(r[4], Value::tuple(vec![Value::Int(16), Value::Int(4)]));
    assert_eq!(r[5], Value::str("float32"));
    // A view of a slice keeps its offset and strides.
    let sliced = t.slice(&[ptl_rt::tensor::Idx::Range { start: Some(1), end: None, step: 1 }, ptl_rt::tensor::Idx::Range { start: None, end: None, step: 2 }]).unwrap();
    let sum = py::eval("lambda a: float(a.sum())").unwrap();
    assert_eq!(py::call(&sum, &[sliced], &[]).unwrap(), Value::Float((4 + 6 + 8 + 10) as f64));
    // The array may outlive the call: keep it in Python, drop our tensor, use it again.
    let keep = py::eval("__import__('types').SimpleNamespace(v=None)").unwrap();
    let push = py::eval("lambda h, a: setattr(h, 'v', a)").unwrap();
    py::call(&push, &[keep.clone(), Value::Tensor(t.clone())], &[]).unwrap();
    drop(t);
    let total = py::eval("lambda h: float(h.v.sum())").unwrap();
    assert_eq!(py::call(&total, &[keep], &[]).unwrap(), Value::Float(66.0));
}

#[test]
fn an_unsupported_numpy_dtype_is_a_p903_fault() {
    need_numpy!();
    let (_, r) = run("import py \"numpy\" as np\nprint(np.arange(3, dtype=\"uint8\"))\n");
    let e = r.unwrap_err();
    assert!(e.contains("P903") && e.contains("astype"), "{e}");
}

#[test]
fn formatter_and_checker_accept_the_import() {
    let src = "import py \"numpy\" as np\nimport py \"math\"\nlet x = np.sum([1, 2])\nprint(x, math.pi)\n";
    let d = potatolang::yukon::check_program(src, "i1.ptl");
    assert!(d.diags.iter().all(|d| !d.is_error()), "{:?}", d.diags);
}

fn rss_kb() -> i64 {
    let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    s.split_whitespace().nth(1).and_then(|n| n.parse::<i64>().ok()).unwrap_or(0) * 4
}

#[test]
fn handles_are_freed_when_the_last_ptl_value_drops() {
    need_python!();
    let before = py::live_handles();
    // A million objects, one live at a time: the table and the process stay flat.
    let warm = "let b = py_import(\"builtins\")\nfor i in range(20000)\n    let o = b.bytearray(64)\nend\n";
    assert_eq!(run(warm).1, Ok(0));
    let rss0 = rss_kb();
    let src = "let b = py_import(\"builtins\")\nvar n = 0\nfor i in range(1000000)\n    let o = b.bytearray(64)\n    n += 1\nend\nprint(n)\n";
    let (out, r) = run(src);
    assert_eq!((out.as_str(), r), ("1000000\n", Ok(0)));
    let grown = rss_kb() - rss0;
    assert!(grown < 20_000, "RSS grew by {grown} kB over 1e6 objects");
    assert!(py::live_handles() <= before + 2, "{} handles stay alive", py::live_handles());
    // A copy of a handle record (field write) and a dict value keep the object alive until the last drop.
    let src = "let b = py_import(\"builtins\")\nlet d = {\"k\": b.bytearray(3)}\nlet x = d[\"k\"]\nprint(len(x), b.str(x))\n";
    let (out, r) = run(src);
    assert_eq!((out.as_str(), r), ("3 bytearray(b'\\x00\\x00\\x00')\n", Ok(0)));
}

#[test]
fn operators_on_handles_use_python_protocols() {
    need_python!();
    let src = "let bi = py_import(\"builtins\")\nlet s = bi.str\nlet fr = py_import(\"fractions\").Fraction\nlet a = fr(1, 2)\nlet b = fr(1, 3)\nprint(s(a + b), s(a - b), s(a * b), s(a / b))\nprint(s(a // b), s(a % b), s(a ** 2), s(-a), s(+a))\nprint(a > b, a < b, a >= a, a <= b, a == fr(2, 4), a != b)\nprint(s(a + 1), s(2 * a), a < 1, 1 > a)\nlet l = py_eval(\"[1, 2, 3]\")\nprint(2 in l, 5 in l, 5 not in l)\nlet st = py_eval(\"{1, 2}\")\nprint(1 in st, 3 in st)\nlet m = py_eval(\"__import__('decimal').Decimal(7)\")\nprint(s(m / 2), s(~bi.int(5)))\n";
    let (out, r) = run(src);
    assert_eq!(r, Ok(0), "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "5/6 1/6 1/6 3/2");
    assert_eq!(lines[1], "1 1/6 1/4 -1/2 1/2");
    assert_eq!(lines[2], "True False True False True True");
    assert_eq!(lines[3], "3/2 1 True True");
    assert_eq!(lines[4], "True False True");
    assert_eq!(lines[5], "True False");
    assert_eq!(lines[6], "3.5 -6");
    let (_, r) = run("let o = py_import(\"builtins\").object()\nprint(o + 1)\n");
    assert!(r.unwrap_err().contains("P902"));
}

#[test]
fn matmul_and_dunder_operators_reach_python_classes() {
    need_python!();
    let src = "let g = py_eval(\"class M:\\n    def __matmul__(s, o): return 42\\n    def __rshift__(s, o): return 'sh'\\n    def __contains__(s, o): return o == 7\\n\")\nlet m = g[\"M\"]()\nprint(m @ m, m >> 1, 7 in m, 8 in m)\n";
    let (out, r) = run(src);
    assert_eq!((out.as_str(), r), ("42 sh True False\n", Ok(0)));
}

#[test]
fn ptl_functions_are_python_callbacks() {
    need_python!();
    let src = "let b = py_import(\"builtins\")\nlet ft = py_import(\"functools\")\nfn neg(x)\n    return 0 - x\nend\nlet k = 10\nprint(b.sorted([3, 1, 2], key=neg), b.sorted([3, 1, 2], key=lambda x: (x - 2) * (x - 2) + k * 0))\nprint(ft.reduce(lambda a, c: a * c + k, [1, 2, 3]))\nprint(b.list(b.map(lambda x: x * x, [1, 2, 3])))\nlet apply = py_eval(\"lambda f, v: f(f(v))\")\nprint(apply(lambda x: x + k, 1))\n";
    let (out, r) = run(src);
    assert_eq!(r, Ok(0), "{out}");
    assert_eq!(out, "[3, 2, 1] [2, 3, 1]\n46\n[1, 4, 9]\n21\n");
}

#[test]
fn callbacks_can_nest_and_their_faults_come_back_intact() {
    need_python!();
    // ptl -> Python -> ptl -> Python -> ptl
    let src = "let apply = py_eval(\"lambda f, v: f(v)\")\nfn inner(v)\n    return v + 1\nend\nfn outer(v)\n    return apply(inner, v) * 2\nend\nprint(apply(outer, 4))\n";
    let (out, r) = run(src);
    assert_eq!((out.as_str(), r), ("10\n", Ok(0)));
    // A ptl fault inside the callback keeps its own code.
    let (_, r) = run("let apply = py_eval(\"lambda f: f()\")\nfn boom()\n    return 1 // 0\nend\napply(boom)\n");
    let e = r.unwrap_err();
    assert!(e.contains("R2") && !e.contains("P902"), "{e}");
    // Python can catch the failure of a callback.
    let src = "let g = py_eval(\"def run(f):\\n    try:\\n        return f()\\n    except RuntimeError as e:\\n        return 'caught'\\n\")\nfn boom()\n    return 1 // 0\nend\nprint(g[\"run\"](boom))\n";
    let (out, r) = run(src);
    assert_eq!((out.as_str(), r), ("caught\n", Ok(0)));
}

#[test]
fn a_callback_outside_its_call_is_a_clean_python_error() {
    need_python!();
    let keep = py::eval("__import__('types').SimpleNamespace(v=None)").unwrap();
    let push = py::eval("lambda h, f: setattr(h, 'v', f)").unwrap();
    let f = Value::Func(ptl_rt::Func::new(ptl_rt::FuncKind::Builtin(0), "len", vec![]));
    py::call(&push, &[keep.clone(), f], &[]).unwrap();
    let call = py::eval("lambda h: h.v([1])").unwrap();
    let e = py::call(&call, &[keep], &[]).unwrap_err();
    assert_eq!(e.code, "P902", "{e:?}");
}

#[test]
fn unique_tensors_become_writable_zero_copy_arrays() {
    need_numpy!();
    let mk = || Tensor::new(ptl_tensor::Tensor::from_vec((0..6).map(|x| x as f32).collect::<Vec<_>>(), &[2, 3]).unwrap());
    let probe = py::eval("lambda a: (a.__array_interface__['data'][0], a.flags.writeable, a.flags.owndata)").unwrap();
    let t = mk();
    let ptr = t.raw().desc().data as i64;
    assert!(t.is_sole_owner());
    let Value::Tuple(r) = py::call(&probe, &[Value::Tensor(t)], &[]).unwrap() else { panic!() };
    assert_eq!(r.as_slice()[0], Value::Int(ptr), "zero-copy");
    assert_eq!(r.as_slice()[1], Value::Bool(true), "unique means writable");
    // Writing through the array reaches the storage the array shares.
    let write = py::eval("lambda a: (a.__setitem__((0, 0), 9.0), a.sum().item())[1]").unwrap();
    assert_eq!(py::call(&write, &[Value::Tensor(mk())], &[]).unwrap(), Value::Float(9.0 + 1.0 + 2.0 + 3.0 + 4.0 + 5.0));
    // A shared tensor stays a read-only view, so ptl value semantics hold.
    let t = mk();
    let Value::Tuple(r) = py::call(&probe, &[Value::Tensor(t.clone())], &[]).unwrap() else { panic!() };
    assert_eq!(r.as_slice()[1], Value::Bool(false));
    let e = py::call(&write, &[Value::Tensor(t.clone())], &[]).unwrap_err();
    assert!(e.msg.contains("read-only"), "{e:?}");
    // A broadcast view (stride 0) is never writable.
    let b = Tensor::new(ptl_tensor::Tensor::from_vec(vec![1.0f32, 2.0, 3.0], &[1, 3]).unwrap().broadcast_to(&[4, 3]).unwrap());
    let Value::Tuple(r) = py::call(&probe, &[Value::Tensor(b)], &[]).unwrap() else { panic!() };
    assert_eq!(r.as_slice()[1], Value::Bool(false));
}
