use potatolang::{vm::yukon, yukon::check_program};
use ptl_rt::builtins::{host::MemoryHost, Runtime};
fn run(source: &str) -> (String, Result<i32, String>) {
    let checked = check_program(source, "vm.ptl");
    let program = yukon::compile(&checked, source, "vm.ptl")
        .map_err(|d| d.one_line())
        .unwrap();
    let mut vm = ptl_vm::Vm::new(&program);
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let result = vm
        .run(&mut rt)
        .map_err(|e| yukon::diagnostic(e, source).one_line());
    (rt.host.output, result)
}
#[test]
fn scalar_calls_and_globals() {
    let s="var g = 0\nfn add(n, step=1)\n    g += step\n    return n + step\nend\nprint(add(4), add(step=3, n=7), g)\n";
    assert_eq!(run(s), ("5 10 4\n".into(), Ok(0)));
}
#[test]
fn read_only_methods_preserve_receiver_places_and_callback_changes() {
    let source = "var s = \"SpUd\"\nprint(s[-1][-1].lower(), s[::-1].strip(), s)\nvar xs = [0]\nfn change()\n    xs[0] = 1\n    return 0\nend\nprint(xs.count(change()), xs)\n";
    assert_eq!(run(source), ("d dUpS SpUd\n1 [1]\n".into(), Ok(0)));
}

#[test]
fn method_receiver_faults_and_none_string_coercion_match_reference() {
    for source in [
        "fn f(s)\n    return s[-1].upper()\nend\nprint(f(\"\"))\n",
        "var s = \"\"\nprint(s[-1].upper())\n",
        "var s = \"Spud\"\ns += None\nprint(s, None + \"Spud\")\n",
        "print((None + \"s\") * 9223372036854775807)\n",
    ] {
        let checked = check_program(source, "vm.ptl");
        let mut reference = potatolang::interp::yukon::Interpreter::new(
            MemoryHost::default(), potatolang::interp::yukon::Options::default(),
        );
        let expected = reference.run_checked(checked.clone(), source, "vm.ptl");
        let program = yukon::compile(&checked, source, "vm.ptl").unwrap();
        let mut runtime = Runtime::new(MemoryHost::default(), 0);
        let actual = ptl_vm::Vm::new(&program).run(&mut runtime)
            .map_err(|e| yukon::diagnostic(e, source));
        assert_eq!(actual, expected, "{source}");
        assert_eq!(runtime.host.output, reference.runtime.host.output, "{source}");
    }
}
#[test]
fn recursion() {
    let s="fn fib(n)\n    if n < 2\n        return n\n    end\n    return fib(n - 1) + fib(n - 2)\nend\nprint(fib(20))\n";
    assert_eq!(run(s), ("6765\n".into(), Ok(0)));
}
#[test]
fn collections_and_closures() {
    let s="var xs = [1, 2, 3]\nlet ys = xs\nxs.append(4)\nxs[0] = 9\nvar offset = 2\nlet f = lambda x: x + offset\noffset = 10\nlet squares = [f(x) for x in xs if x > 2]\nprint(xs, ys, squares, sorted(xs, key=lambda x: -x))\n";
    assert_eq!(
        run(s),
        (
            "[9, 2, 3, 4] [1, 2, 3] [11, 5, 6] [9, 4, 3, 2]\n".into(),
            Ok(0)
        )
    );
}
#[test]
fn loops_break_continue() {
    let s="var n = 0\nvar s = 0\nwhile n < 10\n    n += 1\n    if n == 3\n        continue\n    end\n    if n == 7\n        break\n    end\n    s += n\nend\nfor x in range(3)\n    s += x\nend\nprint(s)\n";
    assert_eq!(run(s), ("21\n".into(), Ok(0)));
}
#[test]
fn formats_and_records() {
    let s="type Point(x, y=2)\nvar p = Point(1)\np.x = 3\nprint(f\"{p.x:04d}:{p.y}\", p, [1, 2, 3][::-1])\n";
    assert_eq!(run(s), ("0003:2 Point(x=3, y=2) [3, 2, 1]\n".into(), Ok(0)));
}
#[test]
fn lazy_translation() {
    let s = "fn cold(x)\n    return x + 1\nend\nprint(1)\n";
    let checked = check_program(s, "vm.ptl");
    let p = yukon::compile(&checked, s, "vm.ptl").unwrap();
    assert!(p
        .functions
        .iter()
        .find(|f| f.name == "fn cold")
        .unwrap()
        .code
        .get()
        .is_none());
    let mut vm = ptl_vm::Vm::new(&p);
    vm.run(&mut Runtime::new(MemoryHost::default(), 0)).unwrap();
    assert!(p
        .functions
        .iter()
        .find(|f| f.name == "fn cold")
        .unwrap()
        .code
        .get()
        .is_none());
}
#[test]
fn faults_retain_stack() {
    let s = "fn divide(x)\n    let local = 3\n    return local / x\nend\nprint(divide(0))\n";
    let c = check_program(s, "vm.ptl");
    let p = yukon::compile(&c, s, "vm.ptl").unwrap();
    let e = ptl_vm::Vm::new(&p)
        .run(&mut Runtime::new(MemoryHost::default(), 0))
        .unwrap_err();
    assert_eq!(e.fault.code, "R201");
    assert_eq!(e.span.line, 3);
    assert_eq!(e.stack.len(), 2);
    assert_eq!(
        e.locals,
        vec![("x".into(), "0".into()), ("local".into(), "3".into())]
    );
}

#[test]
fn corpus_matches_reference() {
    std::thread::Builder::new()
        .stack_size(512 * 1024 * 1024)
        .spawn(|| {
            use std::path::Path;
            fn files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
                for entry in std::fs::read_dir(dir).unwrap() {
                    let p = entry.unwrap().path();
                    if p.is_dir() {
                        files(&p, out);
                    } else if p.extension().is_some_and(|e| e == "ptl") {
                        out.push(p);
                    }
                }
            }
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/yukon");
            let mut paths = vec![];
            files(&root, &mut paths);
            paths.sort();
            let mut failures = vec![];
            for path in &paths {
                let source = std::fs::read_to_string(path).unwrap();
                let file = path.to_str().unwrap();
                let input = std::fs::read_to_string(path.with_extension("in")).unwrap_or_default();
                let checked = check_program(&source, file);
                let mut reference = potatolang::interp::yukon::Interpreter::new(
                    MemoryHost::new(&input),
                    potatolang::interp::yukon::Options::default(),
                );
                let expected = reference.run_checked(checked.clone(), &source, file);
                let mut rt = Runtime::new(MemoryHost::new(&input), 0);
                let actual = yukon::compile(&checked, &source, file).and_then(|program| {
                    let mut vm = ptl_vm::Vm::new(&program);
                    vm.max_depth = 1000;
                    vm.run(&mut rt).map_err(|e| yukon::diagnostic(e, &source))
                });
                if actual != expected || rt.host.output != reference.runtime.host.output {
                    let mut a = actual.clone();
                    let mut e = expected.clone();
                    if let Err(d) = &mut a {
                        d.stack.truncate(3);
                    }
                    if let Err(d) = &mut e {
                        d.stack.truncate(3);
                    }
                    failures.push(format!(
                        "{}\nVM: {:?} {:?}\nR3: {:?} {:?}",
                        path.display(),
                        a,
                        rt.host.output.chars().take(300).collect::<String>(),
                        e,
                        reference
                            .runtime
                            .host
                            .output
                            .chars()
                            .take(300)
                            .collect::<String>()
                    ));
                }
            }
            assert!(
                failures.is_empty(),
                "{} / {} tier differences:\n{}",
                failures.len(),
                paths.len(),
                failures
                    .iter()
                    .take(25)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn deep_calls_use_vm_frames() {
    let s = "fn depth(n)\n    if n == 0\n        return 0\n    end\n    return depth(n - 1) + 1\nend\nprint(depth(5000))\n";
    let c = check_program(s, "vm.ptl");
    let p = yukon::compile(&c, s, "vm.ptl").unwrap();
    let mut vm = ptl_vm::Vm::new(&p);
    vm.max_depth = 6000;
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    assert_eq!(vm.run(&mut rt).unwrap(), 0);
    assert_eq!(rt.host.output, "5000\n");
}

#[test]
fn typed_mutation_fault_preserves_previous_value() {
    let s = "fn bad(x: Any)\n    var xs: list[int] = [1]\n    xs[0] = x\nend\nbad(\"wrong\")\n";
    let c = check_program(s, "vm.ptl");
    let p = yukon::compile(&c, s, "vm.ptl").unwrap();
    let error = ptl_vm::Vm::new(&p)
        .run(&mut Runtime::new(MemoryHost::default(), 0))
        .unwrap_err();
    assert_eq!(error.fault.code, "R206");
    assert!(error.locals.contains(&("xs".into(), "[1]".into())));
}

#[test]
fn test_blocks_run_only_when_requested() {
    let s = "print(1)\ntest \"example\"\n    print(2)\nend\n";
    let c = check_program(s, "vm.ptl");
    let p = yukon::compile(&c, s, "vm.ptl").unwrap();
    let mut vm = ptl_vm::Vm::new(&p);
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    vm.run(&mut rt).unwrap();
    assert_eq!(rt.host.output, "1\n");
    vm.call_entry(p.tests[0].1, &[], &mut rt).unwrap();
    assert_eq!(rt.host.output, "1\n2\n");
}
