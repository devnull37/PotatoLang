//! The bytecode VM against the tree walker (the reference): every program in examples/ and
//! tests/ must give the same output, the same error (message, hint, code, line, column) and the
//! same exit code with both engines. Also some hand-written programs aimed at the VM's own
//! machinery (register reuse, in-place text, globals changed by calls, the uninitialised-slot
//! checks), and `potato test` with both engines.

mod common;
use common::*;
use std::path::{Path, PathBuf};

use potatolang::parse_program;
use potatolang::testing::run_tests_with;

fn all_programs() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().map(|x| x == "ptl").unwrap_or(false) {
                out.push(p);
            }
        }
    }
    let mut v = Vec::new();
    walk(&root().join("examples"), &mut v);
    walk(&root().join("potato_lang").join("tests"), &mut v);
    v
}

/// Both engines on one program: output (with the rendered error) and exit code.
fn both(src: &str, stdin: &str) -> ((String, i32), (String, i32)) {
    (potatolang::run_to_string(src, stdin, 42), potatolang::run_to_string_tree(src, stdin, 42))
}

fn same(src: &str) {
    let (vm, tree) = both(src, "");
    assert_eq!(vm, tree, "VM and tree walker differ on:\n{}", src);
}

#[test]
fn vm_matches_tree_walker_on_every_test_program() {
    let progs = all_programs();
    assert!(progs.len() > 100, "found only {} programs", progs.len());
    let mut failures = Vec::new();
    for path in &progs {
        let src = std::fs::read_to_string(path).unwrap();
        // 1.0 programs (the migrator's tests) don't parse in 2.0: nothing to compare.
        if parse_program(&src).is_err() {
            continue;
        }
        let stdin = stdin_for(path);
        let (vm, tree) = both(&src, &stdin);
        if vm != tree {
            failures.push(format!("{}\n--- tree (exit {})\n{}\n--- vm (exit {})\n{}", path.display(), tree.1, tree.0, vm.1, vm.0));
        }
    }
    assert!(failures.is_empty(), "🥔 {} program(s) differ:\n\n{}", failures.len(), failures.join("\n\n"));
}

#[test]
fn vm_matches_tree_walker_on_potato_test() {
    for path in all_programs() {
        let src = std::fs::read_to_string(&path).unwrap();
        let prog = match parse_program(&src) {
            Ok(p) if !p.tests.is_empty() => p,
            _ => continue,
        };
        let a = run_tests_with(&prog, "", 42, false);
        let b = run_tests_with(&prog, "", 42, true);
        let show = |r: &potatolang::testing::TestReport| {
            let mut s = format!("setup {:?} {:?}\n", r.setup_output, r.setup_error.as_ref().map(|e| e.render("t.ptl", &src, false)));
            for t in &r.results {
                s += &format!("{} {} {:?} {:?}\n", t.name, t.ok, t.output, t.error.as_ref().map(|e| e.render("t.ptl", &src, false)));
            }
            s
        };
        assert_eq!(show(&a), show(&b), "potato test differs on {}", path.display());
    }
}

#[test]
fn globals_changed_by_calls_are_read_in_order() {
    same("var x = 1\nfn bump()\n    x = 50\n    ret 2\nend\nsay x + bump()\nsay x");
    same("var x = 1\nfn bump()\n    x = 50\n    ret 2\nend\nx += bump()\nsay x");
    same("var s = \"a\"\nfn f()\n    s = \"zzz\"\n    ret \"b\"\nend\ns += f()\nsay s");
    same("var xs = [1, 2, 3]\nfn f()\n    xs = [7, 8, 9]\n    ret 0\nend\nxs[f()] = 5\nsay xs");
    same("var xs = [1, 2, 3]\nfn f()\n    xs = [7, 8, 9]\n    ret 1\nend\nsay xs[f()]\nsay xs");
    same("var n = 0\nfn f()\n    n += 1\n    ret n\nend\nsay [n, f(), n, f(), n]\nsay \"{n} {f()} {n}\"");
    same("var n = 0\nfn f()\n    n += 10\n    ret true\nend\nif n == 0 and f()\n    say n\nend\nwhile n < 30 and f()\n    say n\nend");
    same("var a = 3\nfn f()\n    a = 100\n    ret 1\nend\nlet b = a * 2 + f() + a\nsay b");
}

#[test]
fn text_built_in_place_stays_correct() {
    same("var s = \"\"\nfor i in 0..50\n    s += text(i)\nend\nsay s\nsay len(s)");
    same("var s = \"ab\"\nlet t = s\ns += \"c\"\nsay s, t");
    same("var s = \"x\"\nvar keep = [s]\ns += \"y\"\nsay s, keep");
    same("var s = \"x\"\ns = s + s\ns = s + \"!\"\nsay s");
    same("fn build(n)\n    var s = \"\"\n    for i in 0..n\n        s = s + \"{i},\"\n    end\n    ret s\nend\nlet a = build(5)\nlet b = build(5)\nsay a, b, a == b");
    same("var xs = []\nxs += xs\nsay len(xs)\nvar t = \"q\"\nt += [1, \"a\"]\nsay t");
}

#[test]
fn unset_slots_give_the_same_errors() {
    same("fn f()\n    say y\n    var y = 1\nend\nf()");
    same("fn f(a)\n    if a > 0\n        var y = 2\n    end\n    say y\nend\nf(1)\nf(0)");
    same("if false\n    var g = 1\nend\nsay g");
    same("fn f()\n    say later\nend\nf()\nvar later = 3");
    same("fn f()\n    gone = 5\nend\nf()");
    same("var count = 1\nfn f()\n    say cuont\nend\nf()");
    same("var count = 1\nsay cuont");
    same("for i in 0..3\n    if i == 2\n        say z\n    end\n    var z = i\nend");
    same("var t = 0\nwhile t < 3\n    if t > 0\n        say w\n    end\n    var w = t\n    t += 1\nend");
    same("let k = 1\nif k == 1 or q == 2\n    say \"ok\"\nend\nsay q");
}

#[test]
fn loops_and_calls_edge_cases() {
    same("for i in 9223372036854775805..9223372036854775807\n    say i\nend");
    same("for i in 3..1\n    say i\nend\nsay \"done\"");
    same("repeat -2\n    say 1\nend\nrepeat 2.5\n    say 2\nend");
    same("for i in 0..2.0\n    say i\nend");
    same("var xs = [1, 2, 3]\nfor x in xs\n    xs += x\nend\nsay xs");
    same("for c in \"héllo🥔\"\n    write c, \"\"\nend\nsay \"\"");
    same("for x in 5\nend");
    same("fn deep(n)\n    ret deep(n + 1)\nend\ndeep(0)");
    same("fn f(n)\n    if n == 0\n        exit(3)\n    end\n    ret f(n - 1) + 1\nend\nsay f(5)");
    same("fn g()\n    for i in 0..10\n        if i == 3\n            ret i\n        end\n    end\nend\nsay g()");
    same("var total = 0\nfor i in 0..10\n    if i % 2 == 0\n        continue\n    end\n    if i > 7\n        break\n    end\n    total += i\nend\nsay total");
    same("fn f(a, b)\n    ret a - b\nend\nsay f(f(10, 3), f(2, 1))");
    same("say 9223372036854775807 + 1");
    same("say -9223372036854775807 - 2");
    same("let m = -9223372036854775807 - 1\nsay -m");
    same("say 7 / -1, -7 % 3, 7.5 % 2, 2 ^ 10, 2 ^ -1, 10 / 4.0");
    same("say 1 < 2.5, 2.5 >= 2, \"a\" < \"b\", 1 == 1.0, [1, 2] == [1, 2.0]");
    same("say 1 < \"a\"");
    same("if 1 < 2 and 3\n    say 1\nend");
    same("say not 3");
    same("say random(1, 6), random(1, 6), random(), pick([1, 2, 3]), shuffle([1, 2, 3, 4])");
    same("assert 1 + 1 == 3");
    same("var xs = [[1, 2], [3]]\nxs[0][1] += 10\nxs[1] += 4\nremove(xs[0], 1)\nsay xs");
    same("var xs = [1]\nremove(xs, 5)");
    same("say [1, 2][2]");
    same("say \"abc\"[-1], \"abc\"[3]");
    same("exit(2.5)");
    same("sleep(\"x\")");
}
