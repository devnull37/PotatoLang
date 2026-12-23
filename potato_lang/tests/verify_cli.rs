//! `potato verify` from outside: what it finds, how small it makes the inputs, exit codes, JSON.

use std::path::PathBuf;
use std::process::Command;

fn verify(args: &[&str]) -> (i32, String) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/verify");
    // no place for saved results: each test runs
    potato("verify", args, &dir, "/dev/null/none")
}

fn potato(command: &str, args: &[&str], dir: &std::path::Path, cache: &str) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_potato")).arg(command).args(args).current_dir(dir).env("POTATO_CACHE_DIR", cache).output().expect("run potato");
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
}

fn has(text: &str, parts: &[&str]) {
    for p in parts {
        assert!(text.contains(p), "missing {p:?} in:\n{text}");
    }
}

#[test]
fn finds_small_inputs_and_replays_them() {
    let (code, out) = verify(&["demo.py"]);
    assert_eq!(code, 1);
    has(&out, &[
        "prop_days     all 24 cases", "prop_sort     200 random cases", "xs = [100]\n", "n = 123457\n", "s = 'x'\n",
        "price = 0\n    percent = 100\n", "xs = [-1]\n", "ContractError: ensures of discount",
        "Item(name='a', qty=1, tag=None), Item(name='a', qty=1, tag=None)]", "assert sum(xs) < 100",
        // both orders of two tasks, and the same test with a lock
        "test_lock     all 4 schedules", "FAILED  test_race", "order: Task-2, Task-3, Task-2", "| some text",
        "Rivers        all 10 states, 20 moves", "'inner' -> (True, False)\n    'outer' -> (True, True)", "deadlock: no action is possible",
        "7 passed, 14 failed",
    ]);
    // the same seed gives the same cases (the last line has the time)
    let tests = |out: &str| out.rsplit_once("\n\n").expect("a last line").0.to_string();
    assert_eq!(tests(&out), tests(&verify(&["demo.py"]).1));
    let (code, out) = verify(&["demo.py", "--replay", "test_race:0.0.0"]);
    assert_eq!(code, 1);
    has(&out, &["FAILED  test_race", "0 passed, 1 failed"]);
}

#[test]
fn a_stopped_test_does_not_stop_the_others() {
    let (code, out) = verify(&["stops.py", "shop.py"]);
    assert_eq!(code, 1);
    has(&out, &[
        "n = 4\n    R223", "n = 6\n    R222 capability denied: os.listdir", "n = 3\n    R224",
        "parameter `n` needs an annotation, like `n: int`", "no input is allowed", "ok      prop_discount", "2 passed, 5 failed",
    ]);
}

#[test]
fn mutants_show_what_no_test_finds() {
    let (code, out) = verify(&["shop.py", "--mutants"]);
    assert_eq!(code, 0);
    has(&out, &["the tests found 4 of 15 small changes (27%)", "shop.py:9:16  >= -> >  if percent >= 50:"]);
    assert_eq!(verify(&["shop.py", "--min-score", "50"]).0, 1);
}

#[test]
fn json_and_usage() {
    let (code, out) = verify(&["demo.py", "-k", "bad_sum", "--json"]);
    assert_eq!(code, 1);
    has(&out, &[r#"{"schema":"ptl.verify/1","ok":false,"passed":0,"failed":1"#, r#""inputs": [["xs", "[100]"]]"#, r#""where": "demo.py:22""#]);
    let (code, out) = verify(&["shop.py", "--list"]);
    assert_eq!((code, out.as_str()), (0, "shop.py:26: prop_discount\nshop.py:30: test_discount\n"));
    for (args, text) in [
        (&[][..], "give a Python file"), (&["none.py"], "cannot read none.py"), (&["shop.py", "-k", "zzz"], "the names are: prop_discount, test_discount"),
        (&["shop.py", "--runs", "0"], "--runs needs a whole number"), (&["shop.py", "--replay", "x"], "NAME:TAPE"),
        (&["shop.py", "--replay", "test_discount:??"], "is not a tape"), (&["--what"], "unknown option --what"),
    ] {
        let (code, out) = verify(args);
        assert_eq!(code, 2, "{args:?}");
        has(&out, &[text]);
    }
}

#[test]
fn the_budget_of_all_cases_is_not_a_failure() {
    let (code, out) = verify(&["budget.py", "--fuel", "1500000"]);
    assert_eq!(code, 1);
    has(&out, &[
        "ok      prop_slow", "the limit R223 ended the search after", "no case failed",
        // the failure counts, although the search for a smaller one used the rest of the fuel
        "FAILED  prop_late", "AssertionError", "the limit R223 ended the search for smaller inputs",
        // the flags and the other files are part of the line
        "replay: potato verify budget.py --fuel 1500000 --replay prop_late:",
        // the coroutine behind a plain decorator runs
        "FAILED  test_wrapped", "ok      test_orders", "1000 schedules in order and 200 random",
        "2 passed, 2 failed",
    ]);
}

#[test]
fn a_limit_does_not_hide_a_failure() {
    let (code, out) = verify(&["honest.py", "helper.py", "--fuel", "1000000", "--memory-mb", "32"]);
    assert_eq!(code, 1);
    has(&out, &[
        // the case that the limit cut off fails on its own
        "FAILED  prop_last", "n = 4\n    AssertionError", "--replay prop_last:4",
        // nothing ran: every input was skipped
        "FAILED  prop_none", "no input is allowed: all",
        // the second run has more memory, and that is not the answer
        "FAILED  test_memory", "R224",
        // tests that a decorator of another file or `partial` made
        "FAILED  test_wrapped", "FAILED  test_part", "FAILED  test_gen", "its body did not run",
        "FAILED  prop_big", "ok      prop_idle", "1 passed, 7 failed",
    ]);
    // numbers of any size replay
    let line = out.lines().find(|l| l.contains("--replay prop_big:")).expect("a replay line").trim();
    let tape = line.rsplit(' ').next().expect("a tape");
    let (code, again) = verify(&["honest.py", "helper.py", "--replay", tape]);
    assert_eq!(code, 1);
    has(&again, &["FAILED  prop_big", "0 passed, 1 failed"]);
    // the unchanged code uses most of the budget, and its tests find nothing
    has(&verify(&["honest.py", "helper.py", "-k", "idle", "--fuel", "1000000", "--mutants"]).1, &["the tests found 0 of "]);
}

#[test]
fn many_tests_share_one_load_and_no_state() {
    let dir = std::env::temp_dir().join(format!("ptl-verify-many-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("other")).expect("a folder");
    let mut text = String::from("COUNT = [0]\ndef bump():\n    COUNT[0] += 1\n    return COUNT[0]\ndef unused(n):\n    return n + 5\n");
    for i in 0..120 {
        text += &format!("def test_{i}():\n    assert bump() == 1\n");
    }
    let path = |name: &str| dir.join(name).to_str().expect("a path").to_string();
    std::fs::write(path("many.py"), &text).expect("write");
    let (code, out) = verify(&[&path("many.py")]);
    assert_eq!(code, 0, "{out}");
    has(&out, &["120 passed"]);
    // the tests fail together in one sandbox, but that does not count as a change that they find
    std::fs::write(path("few.py"), text.split("def test_2()").next().expect("a start")).expect("write");
    has(&verify(&[&path("few.py"), "--mutants"]).1, &["few.py:6:14  + -> -  return n + 5", "few.py:6:16  5 -> 6"]);
    // two files that are the same module cannot both be imported
    std::fs::write(path("other/many.py"), "def test_a(): assert False\n").expect("write");
    let (code, out) = verify(&[&path("other/many.py"), &path("many.py")]);
    assert_eq!(code, 2);
    has(&out, &["are the same module `many`"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_examples_in_the_guides_pass() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let dir = std::env::temp_dir().join(format!("ptl-verify-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let mut ran = 0;
    for page in ["skills/ptl/SKILL.md", "skills/ptl/references/verify.md", "docs/guides/compare.md"] {
        let text = std::fs::read_to_string(root.join(page)).expect(page);
        for block in text.split("```python\n").skip(1) {
            let code = block.split("```").next().expect("an end");
            let file = dir.join(format!("example_{ran}.py"));
            std::fs::write(&file, code).expect("write");
            let (status, out) = verify(&[file.to_str().expect("a path")]);
            assert_eq!(status, 0, "{page}:\n{code}\n{out}");
            ran += 1;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(ran, 8);
}

#[test]
fn the_guide_is_in_the_binary() {
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_potato")).arg("guide").args(args).output().expect("run potato");
        (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned())
    };
    assert!(run(&[]).1.contains("name: ptl\n"));
    assert!(run(&["traps"]).1.starts_with("# traps"));
    assert_eq!(run(&["nothing"]).0, Some(2));
}

#[test]
fn proves_for_every_input_or_says_why_not() {
    let (code, out) = verify(&["proofs.py", "--prove"]);
    assert_eq!(code, 1);
    has(&out, &[
        "ok      prop_clamp    proved for every input\n", "ok      prop_total    proved for every input\n",
        "ok      square_root   proved for every input\n", "ok      prop_share    proved for every input\n",
        "ok      prop_three    proved for every input\n", "ok      prop_collatz  proved for every input, if the loops end\n",
        // the random cases do not find this number
        "FAILED  prop_rare", "n = 12345679\n", "note: the proof found this input", "--replay prop_rare:",
        "NO PROOF  prop_sorted   200 random cases, proved for lists of up to 3 items\n",
        "NO PROOF  prop_half     200 random cases\n          it computes with a float\n", "ok      test_one      1 run\n",
        "9 passed, 1 failed, 6 proved, 2 without a proof",
    ]);
    // without `--prove` a missing proof is no failure
    let (code, out) = verify(&["proofs.py", "-k", "prop_half"]);
    assert_eq!(code, 0, "{out}");
    has(&out, &["ok      prop_half  200 random cases\n", "1 passed in"]);
    let (code, out) = verify(&["proofs.py", "-k", "prop_half", "--prove"]);
    assert_eq!(code, 1, "{out}");
    let (code, out) = verify(&["proofs.py", "--no-prove"]);
    assert_eq!(code, 0, "{out}");
    has(&out, &["ok      prop_rare     200 random cases\n", "10 passed in"]);
    let (_, out) = verify(&["proofs.py", "-k", "clamp", "--json"]);
    has(&out, &["\"proof\":{\"every_input\":true,\"text\":\"proved for every input\"}", "\"ok\":true"]);
}

#[test]
fn a_saved_result_lasts_until_its_code_changes() {
    let dir = std::env::temp_dir().join(format!("ptl-saved-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cache = dir.join("cache").display().to_string();
    let rates = "RATE = 2\n\ndef rate():\n    return RATE\n\ndef other():\n    return 1\n";
    let shop = "from rates import other, rate\n\ndef double(n):\n    return n * rate()\n\ndef prop_double(n: int):\n    assert double(n) == n + n\n\n\
                def test_other():\n    assert other() == 1\n\ndef prop_text(s: str):\n    assert s + s == s * 2\n\ndef test_bad():\n    assert other() == 2\n";
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("rates.py", rates);
    write("shop.py", shop);
    let run = |more: &[&str]| potato("verify", &[&["shop.py", "rates.py"], more].concat(), &dir, &cache).1;
    let saved = |out: &str| out.lines().filter(|l| l.contains("(saved)")).map(|l| l.split_whitespace().nth(1).unwrap_or_default().to_string()).collect::<Vec<_>>();
    let first = run(&[]);
    assert!(saved(&first).is_empty(), "{first}");
    has(&first, &["ok      prop_double  proved for every input\n", "3 passed, 1 failed, 1 proved in"]);
    // a failure runs again, a success does not
    let again = run(&[]);
    assert_eq!(saved(&again), ["prop_double", "test_other", "prop_text"], "{again}");
    has(&again, &["proved for every input (saved)", "FAILED  test_bad", "3 saved from an earlier run"]);
    // a comment and another function change nothing; the body of a used function does
    write("rates.py", &rates.replace("def rate():", "# the rate\ndef rate():"));
    assert_eq!(saved(&run(&[])).len(), 3);
    write("rates.py", &rates.replace("return RATE", "return RATE + 0"));
    assert_eq!(saved(&run(&[])), ["test_other", "prop_text"]);
    write("rates.py", &rates.replace("RATE = 2", "RATE = 3"));
    let changed = run(&[]);
    assert_eq!(saved(&changed), ["test_other", "prop_text"]);
    has(&changed, &["FAILED  prop_double"]);
    // the first text again, other flags, and no cache
    write("rates.py", rates);
    assert_eq!(saved(&run(&[])).len(), 3);
    assert!(saved(&run(&["--runs", "50"])).is_empty());
    assert!(saved(&run(&["--no-cache"])).is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The cases of a text file: `=== name`, then for each file `--- path` and its lines.
fn cases(text: &str) -> Vec<(&str, Vec<(&str, &str)>)> {
    text.split("=== ").skip(1).map(|case| {
        let (name, files) = case.split_once('\n').unwrap();
        (name, files.split("--- ").skip(1).map(|f| f.split_once('\n').unwrap()).collect())
    }).collect()
}

/// Runs `each` for all cases, some at the same time, each with a directory of its own.
fn each_case(text: &str, each: impl Fn(&str, &[(&str, &str)], &std::path::Path) -> Option<String> + Sync) {
    let all = cases(text);
    let home = std::env::temp_dir().join(format!("ptl_cases_{}_{}", std::process::id(), text.len()));
    let bad: Vec<String> = std::thread::scope(|s| {
        let jobs: Vec<_> = all.chunks(all.len().div_ceil(4)).map(|some| {
            let (home, each) = (&home, &each);
            s.spawn(move || {
                some.iter().filter_map(|(name, files)| {
                    let dir = home.join(name);
                    std::fs::create_dir_all(&dir).unwrap();
                    each(name, files, &dir)
                }).collect::<Vec<_>>()
            })
        }).collect();
        jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
    });
    std::fs::remove_dir_all(&home).unwrap();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_program_proves_its_own_functions() {
    let run = |code: &str| potato("sandbox", &["-e", code], std::path::Path::new("."), "/dev/null/none").1;
    let half = "from ptl_verify import prove\nN = 2\ndef half(n): return n // N\ndef prop_half(n: int): assert half(n) * 2 <= n\ndef prop_not(n: int): assert half(n) != 123456789\n";
    has(&run(&format!("{half}print(prove(prop_half))\nprint(prove(prop_not))\nN = 0\n")), &["prop_half: ok, proved for every input", "prop_not: failed\n  n = 246913578"]);
    // the text of the program is not what runs at that moment
    has(&run(&format!("{half}print(prove(prop_half))\nN = 0\nprint(prove(prop_half))\n")), &["not proved: the program goes on between its tests"]);
    let rate = "from ptl_verify import prove\nRATE = 10\ndone = []\ndef prop_a(n: int):\n    if RATE == 20 or done: assert n * 3 + 1 != 123456789012346\ndef prop_b(n: int): assert n + 0 == n\n";
    has(&run(&format!("{rate}RATE = 20; print(prove(prop_a))\n")), &["prop_a: not proved: the program changed `RATE`"]);
    has(&run(&format!("{rate}done.append(prove(prop_b))\nprint(prove(prop_a))\n")), &["prop_a: not proved: the program changed `done`"]);
    has(&run(&format!("{rate}if __name__ == '__main__':\n    RATE = 20\nprint(prove(prop_a))\n")), &["prop_a: not proved: the program changed `RATE`"]);
    has(&run(&format!("{rate}if __name__ == '__main__':\n    print(prove(prop_a))\n")), &["prop_a: ok, proved for every input"]);
}

#[test]
fn a_program_that_changed_is_not_proved() {
    // before the test, in the main block, what the property compares
    for (first, then, guard) in [
        ("def fee(n): return n", "    def fee(n): return n + 1", "fee(1) == 2"),
        ("double = lambda n: n * 2", "    double = lambda n: n * 3", "double(1) != 2"),
        ("class Cents(int): pass\nfee = Cents(1)", "    fee = Cents(2)", "fee == 2"),
        ("from functools import partial\ndef add(a, b): return a + b\nfee = partial(add, 0)", "    fee = partial(add, 1)", "fee(1) == 2"),
        ("class Fee:\n    def __init__(self, n): self.n = n\n    def of(self): return self.n\nfee = Fee(0).of", "    fee = Fee(1).of", "fee() == 1"),
        ("class Fee:\n    def of(self): return 0", "    class Fee:\n        def of(self): return 1", "Fee().of() == 1"),
        ("from collections import defaultdict\nseen = defaultdict(int)", "    seen.default_factory = lambda: 1", "seen[4] == 1"),
        ("from collections import deque\nlast = deque(maxlen=5)", "    last = deque(maxlen=2)", "last.maxlen == 2"),
        ("__rate = 1", "    __rate = 2", "__rate == 2"),
        ("LIMITS = {'a': [1, (2, 3)]}", "    LIMITS['a'][1] = (2, 4)", "LIMITS['a'][1][1] == 4"),
    ] {
        let code = |then: &str| format!("from ptl_verify import prove\n{first}\ndef prop_a(n: int):\n    if {guard}: assert n * 3 + 1 != 123456789012346\nif __name__ == '__main__':\n{then}\n    print(prove(prop_a))\n");
        let run = |code: String| potato("sandbox", &["-e", &code], std::path::Path::new("."), "/dev/null/none").1;
        has(&run(code(then)), &["not proved: the program changed"]);
        has(&run(code("")), &["proved for every input"]);
    }
}

#[test]
fn nothing_wrong_is_proved() {
    // each program has a property that is false for some input, or that nobody can prove
    each_case(include_str!("verify/not_proved.txt"), |name, files, dir| {
        let names: Vec<&str> = files.iter().map(|f| f.0).collect();
        for (file, text) in files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        let (code, out) = potato("verify", &[&["--prove"], &names[..]].concat(), dir, "/dev/null/none");
        (code != 1 || out.contains("proved for") || !out.contains("prop_a")).then(|| format!("{name}: {code}\n{out}"))
    });
}

#[test]
fn a_saved_result_is_the_result_of_a_run() {
    // each case has files before and after an edit that can change the result
    each_case(include_str!("verify/cache_cases.txt"), |name, files, dir| {
        let cache = dir.join("cache");
        let run = |when: &str, cache: &str| {
            let names: Vec<&str> = files.iter().filter_map(|f| f.0.strip_prefix(when)).collect();
            for (file, text) in files.iter().filter(|f| f.0.starts_with(when)) {
                std::fs::write(dir.join(&file[when.len()..]), text).unwrap();
            }
            potato("verify", &names, dir, cache).0
        };
        let cache = cache.to_str().unwrap();
        run("before/", cache);
        let (saved, real) = (run("after/", cache), run("after/", "/dev/null/none"));
        (saved != real).then(|| format!("{name}: {saved} with saved results, {real} without"))
    });
}

#[test]
fn effects_go_through_calls_and_have_limits() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/verify");
    let run = |args: &[&str]| potato("effects", args, &dir, "/dev/null/none");
    let (code, out) = run(&["effects.py"]);
    assert_eq!(code, 1, "{out}");
    has(&out, &[
        "load  read\n    read: open(name)  (effects.py:", "report  read, network\n", "through load)", "save  write\n", "more than it may: write",
        "Store.push  network\n", "dynamic  anything\n", "(the file itself)  environment\n", "1 other function touches nothing", "1 function can touch more than allowed",
    ]);
    assert!(!out.contains("total  "), "{out}");
    let (code, out) = run(&["effects.py", "--allow", "files,network,anything", "--json"]);
    assert_eq!(code, 1);
    has(&out, &["\"schema\":\"ptl.effects/1\"", "\"extra\": [\"environment\"]"]);
    let (code, out) = run(&["demo.py", "--allow", "none"]);
    assert_eq!(code, 1, "{out}");
    let (code, out) = run(&["proofs.py", "--allow", "none", "--all"]);
    assert_eq!(code, 0, "{out}");
    has(&out, &["clamp  nothing", "Money.share  nothing"]);
    // names, objects, decorators, libraries and limits: each answer
    let (code, out) = run(&["effects/flows.py", "effects/base.py", "--all"]);
    assert_eq!(code, 1);
    assert_eq!(out, std::fs::read_to_string(dir.join("effects/flows.out")).unwrap());
    // tables of functions, protocols, methods that a library or Python calls, and what libraries do
    let names = ["answers", "bus", "clients", "hooks", "notes", "protocol", "registry", "tables"].map(|n| format!("effects/{n}.py"));
    let (code, out) = run(&[&names.each_ref().map(|n| &**n)[..], &["--all"]].concat());
    assert_eq!(code, 0, "{out}");
    assert_eq!(out, std::fs::read_to_string(dir.join("effects/calls.out")).unwrap());
    for (text, why) in [("@needs\ndef f(): return 1", "write `@needs()`"), ("@needs('disk')\ndef f(): return 1", "`disk` is not a thing"), ("@needs(LIST)\ndef f(): return 1", "takes words"), ("def f():\n    @needs()\n    def g(): pass", "function inside a function")] {
        let home = std::env::temp_dir().join(format!("ptl_effects_{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("bad.py"), format!("from ptl_verify import needs\n{text}\n")).unwrap();
        let (code, out) = potato("effects", &["bad.py"], &home, "/dev/null/none");
        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!(code, 2, "{out}");
        has(&out, &[why]);
    }
    let (code, out) = run(&["effects.py", "--allow", "fils"]);
    assert_eq!(code, 2);
    has(&out, &["`fils` is not a thing that code can need", "files, read, write, network"]);
}
