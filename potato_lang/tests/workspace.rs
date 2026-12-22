//! Stateful, transactional sandbox workspaces: state kept across turns (Python and Yukon),
//! rollback on every kind of failure, fresh budgets per turn, and O(1) copy-on-write
//! snapshots, forks and restores.
use potatolang::sandbox::{Dialect, ExecutionReceipt, Sandbox, SandboxPolicy, SandboxWorkspace};
use ptl_rt::Value;
use std::time::Instant;

// The metering allocator makes memory budgets measure the live heap.
#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

#[track_caller]
fn ok(ws: &mut SandboxWorkspace, code: &str) -> ExecutionReceipt {
    let r = ws.eval(code);
    assert!(r.ok, "turn failed:\n{code}\n{}", r.to_json());
    r
}

#[track_caller]
fn result(ws: &mut SandboxWorkspace, code: &str) -> String {
    ok(ws, code).result_json
}

#[track_caller]
fn fails(ws: &mut SandboxWorkspace, code: &str, expected: &str) -> ExecutionReceipt {
    let r = ws.eval(code);
    assert!(!r.ok, "expected {expected}, the turn succeeded:\n{code}\n{}", r.to_json());
    assert_eq!(r.error.as_ref().map(|e| e.code.as_str()), Some(expected), "{}", r.to_json());
    r
}

fn file(ws: &SandboxWorkspace, path: &str) -> Option<String> {
    ws.virtual_fs().get(path).map(|b| String::from_utf8_lossy(b).into_owned())
}

fn json(v: &Option<Value>) -> String {
    v.as_ref().map_or("<missing>".into(), potatolang::sandbox::value_json)
}

fn python() -> SandboxWorkspace {
    Sandbox::strict_python().with_virtual_text("data.csv", "a,b\n1,2\n3,4\n5,6\n").workspace()
}

// ---------------------------------------------------------------------------------------------
// state across turns

#[test]
fn python_turns_keep_variables_functions_imports_and_files() {
    let mut ws = python();
    ok(&mut ws, "import numpy as np\nrows = csv.read_dicts(\"data.csv\")\nw = np.ones((4, 4))");
    assert_eq!(result(&mut ws, "def score(xs): return len(xs) * float(np.mean(w))\nscore(rows)"), "3.0");
    let r = ok(&mut ws, "with open(\"out.txt\", \"w\") as f: f.write(str(score(rows)))");
    assert_eq!(r.virtual_files_written, vec!["out.txt".to_string()]);
    assert_eq!(file(&ws, "out.txt").as_deref(), Some("3.0"));
    // The file stays for later turns, which can read and append to it.
    assert_eq!(result(&mut ws, "with open(\"out.txt\") as f: text = f.read()\ntext + \"!\""), "\"3.0!\"");
    let r = ok(&mut ws, "with open(\"out.txt\", \"a\") as f: f.write(\"|\" + str(len(rows)))");
    assert_eq!(r.virtual_files_written, vec!["out.txt".to_string()]);
    assert_eq!(file(&ws, "out.txt").as_deref(), Some("3.0|3"));
    // `f` stays bound after `with ... as f`, as in Python (names in the order they were made).
    assert_eq!(ws.variables(), vec!["rows", "w", "f", "text"]);
    assert_eq!(ws.definitions(), vec!["score"]);
    assert_eq!(ws.turns(), 5);
}

#[test]
fn python_turns_keep_every_kind_of_value() {
    let mut ws = python();
    ok(
        &mut ws,
        "from dataclasses import dataclass\n@dataclass\nclass Point:\n    x: int\n    y: int\n\
         n = 7\nf = 2.5\ns = \"spud\"\nflag = True\nxs = [1, 2, 3]\nd = {\"a\": 1}\nst = {1, 2}\nt = (1, \"x\")\np = Point(3, 4)\n\
         import numpy as np\nm = np.arange(6.0).reshape((2, 3))\n",
    );
    ok(&mut ws, "xs.append(n)\nd[\"b\"] = len(s)\nst.add(9)\np = Point(p.x + 1, p.y)\nm = m * 2.0\nf = f * 2");
    assert_eq!(
        result(&mut ws, "[n, f, s, flag, sum(xs), d[\"b\"], len(st), t[1], p.x + p.y, float(np.sum(m))]"),
        "[7, 5.0, \"spud\", true, 13, 4, 3, \"x\", 8, 30.0]"
    );
    assert_eq!(json(&ws.get("xs")), "[1, 2, 3, 7]");
    // A later turn may bind a name again with another type (a fresh Python binding).
    assert_eq!(result(&mut ws, "n = \"seven\"\nn + \"!\""), "\"seven!\"");
    // Functions can be redefined.
    ok(&mut ws, "def twice(v): return v * 2");
    assert_eq!(result(&mut ws, "def twice(v): return v * 3\ntwice(2)"), "6");
    assert_eq!(result(&mut ws, "twice(5)"), "15");
}

#[test]
fn yukon_turns_keep_variables_functions_records_tensors_and_files() {
    let mut ws = Sandbox::strict().workspace();
    ok(&mut ws, "type Point(x: int, y: int)\nvar pts = [Point(1, 2), Point(3, 4)]\nlet t = ones(2, 2)\nvar seen: dict[str, int] = {}\n");
    ok(&mut ws, "fn norm1(p: Point) -> int\n    return abs(p.x) + abs(p.y)\nend\npts.append(Point(5, 6))\nseen[\"a\"] = 1\n");
    assert_eq!(result(&mut ws, "var total = 0\nfor p in pts\n    total += norm1(p)\nend\ntotal"), "21");
    assert_eq!(result(&mut ws, "total + len(seen) + int(sum(t))"), "26");
    ok(&mut ws, "write_file(\"log.txt\", str(total))\n");
    assert_eq!(result(&mut ws, "read_file(\"log.txt\")"), "\"21\"");
    // A top-level loop variable stays bound after the loop.
    assert_eq!(ws.variables(), vec!["pts", "t", "seen", "total", "p"]);
    assert_eq!(ws.definitions(), vec!["Point", "norm1"]);
}

#[test]
fn dialects_mix_in_one_workspace() {
    let mut ws = python();
    // Data crosses between the languages; functions and classes stay in their own.
    ok(&mut ws, "xs = [1, 2, 3]\ndef double(v): return v * 2");
    assert_eq!(ws.eval_with_dialect("var ys = []\nfor x in xs\n    ys.append(x * 2)\nend\nys", Dialect::Yukon).result_json, "[2, 4, 6]");
    assert_eq!(result(&mut ws, "double(ys[0])"), "4");
    assert_eq!(result(&mut ws, "sum(ys) + len(xs)"), "15");
}

#[test]
fn host_tools_answer_in_every_turn() {
    let mut ws = python();
    ws.register_tool("price", |args, _| match args.first() {
        Some(Value::Int(n)) => Ok(Value::Int(n * 10)),
        _ => Err("price needs an int".into()),
    });
    ok(&mut ws, "prices = [tools.price(i) for i in range(3)]");
    let r = ok(&mut ws, "total = sum(prices) + tools.price(5)\ntotal");
    assert_eq!(r.result_json, "80");
    assert_eq!(r.tool_calls.len(), 1);
    assert_eq!(r.tool_calls[0].call_id, 1);
    // An unknown tool is R222 and rolls the turn back.
    fails(&mut ws, "total = 0\ntools.missing(1)", "R222");
    assert_eq!(json(&ws.get("total")), "80");
}

#[test]
fn rng_continues_across_turns_and_is_deterministic() {
    let draw = || {
        let mut ws = python();
        ok(&mut ws, "import random\na = random.random()");
        let b = result(&mut ws, "random.random()");
        (json(&ws.get("a")), b)
    };
    let (a, b) = draw();
    assert_ne!(a, b, "the second turn must continue the random stream");
    assert_eq!(draw(), (a, b));
}

#[test]
fn try_except_functions_work_in_later_turns() {
    let mut ws = python();
    ok(&mut ws, "def safe_div(a, b):\n    try:\n        return a // b\n    except ZeroDivisionError:\n        return -1");
    assert_eq!(result(&mut ws, "[safe_div(7, 2), safe_div(1, 0)]"), "[3, -1]");
    assert_eq!(result(&mut ws, "try:\n    v = 1 // 0\nexcept ZeroDivisionError:\n    v = 0\nv + safe_div(9, 3)"), "3");
    assert_eq!(result(&mut ws, "safe_div(8, 0)"), "-1");
    assert_eq!(ws.definitions(), vec!["safe_div"]);
}

#[test]
fn a_kept_result_is_not_the_result_of_later_turns() {
    let mut ws = python();
    assert_eq!(result(&mut ws, "result = 5"), "5");
    assert_eq!(result(&mut ws, "x = 1"), "null");
    assert_eq!(result(&mut ws, "result = result + 1"), "6");
}

#[test]
fn function_values_are_kept_in_python() {
    let mut ws = python();
    assert_eq!(result(&mut ws, "key = lambda r: r * 2\nkept = key(4)\nkept"), "8");
    assert_eq!(ws.variables(), vec!["kept"]);
    assert_eq!(ws.definitions(), vec!["key"]);
    assert_eq!(result(&mut ws, "key(1)"), "2");
}

// ---------------------------------------------------------------------------------------------
// rollback

/// A workspace with a list, a dict and a file, and a check that they are unchanged.
fn rollback_case(policy: SandboxPolicy, bad: &str, expected: &str) {
    let mut ws = Sandbox::new(policy.with_dialect(Dialect::Python)).with_virtual_text("notes.txt", "v1").workspace();
    ok(&mut ws, "xs = [1, 2]\nd = {\"k\": 1}\ndef f(): return 1");
    let before = ws.snapshot();
    let r = fails(&mut ws, &format!("xs.append(3)\nd[\"k\"] = 2\nwith open(\"notes.txt\", \"w\") as fh: fh.write(\"v2\")\nnew_var = 5\ndef f(): return 2\n{bad}"), expected);
    if expected == "R222" {
        assert!(!r.capabilities_denied.is_empty(), "{}", r.to_json());
    }
    assert_eq!(json(&ws.get("xs")), "[1, 2]", "{expected}");
    assert_eq!(json(&ws.get("d")), "{\"k\": 1}");
    assert_eq!(file(&ws, "notes.txt").as_deref(), Some("v1"));
    assert_eq!(ws.variables(), vec!["xs", "d"]);
    assert_eq!(result(&mut ws, "f()"), "1");
    assert_eq!(ws.turns(), 2);
    assert_eq!(before.variables(), ws.variables());
}

#[test]
fn runtime_error_rolls_back() {
    rollback_case(SandboxPolicy::strict(), "1 // 0", "R201");
}

#[test]
fn capability_denial_rolls_back() {
    rollback_case(SandboxPolicy::strict(), "with open(\"/etc/hostname\") as fh: leak = fh.read()", "R222");
}

#[test]
fn fuel_exhaustion_rolls_back() {
    rollback_case(SandboxPolicy::strict().with_fuel(Some(20_000)), "i = 0\nwhile True:\n    i += 1", "R223");
}

#[test]
fn memory_limit_rolls_back() {
    rollback_case(SandboxPolicy::strict(), "big = \"a\" * 100000000\nlen(big)", "R224");
}

#[test]
fn compile_error_and_exit_roll_back() {
    let mut ws = python();
    ok(&mut ws, "x = 1");
    let r = ws.eval("x = 2\ny = undefined_name + 1");
    assert!(!r.ok);
    let r2 = ws.eval("x = 3\nexit(2)");
    assert_eq!(r2.exit_code, 2, "{}", r2.to_json());
    assert_eq!(json(&ws.get("x")), "1");
    assert_eq!(ws.variables(), vec!["x"]);
}

#[test]
fn every_turn_gets_fresh_budgets() {
    let policy = SandboxPolicy::strict_python().with_fuel(Some(3_000)).with_output(Some(1_000));
    let mut ws = Sandbox::new(policy).workspace();
    ok(&mut ws, "total = 0");
    for _ in 0..10 {
        // Each turn uses most of the fuel and output budget on its own.
        let r = ok(&mut ws, "for i in range(400):\n    total += 1\nprint(\"x\" * 800)");
        assert!(r.fuel_used < 3_000, "{}", r.fuel_used);
    }
    assert_eq!(json(&ws.get("total")), "4000");
    // The same limits still hold within one turn.
    fails(&mut ws, "for i in range(100000):\n    total += 1", "R223");
    fails(&mut ws, "print(\"x\" * 2000)", "R226");
    assert_eq!(json(&ws.get("total")), "4000");
}

// ---------------------------------------------------------------------------------------------
// snapshots, forks, restore, reset

#[test]
fn twenty_forks_are_isolated() {
    let mut ws = Sandbox::strict_python().with_virtual_text("shared.txt", "base").workspace();
    ok(&mut ws, "import numpy as np\nxs = list(range(1000))\nd = {\"n\": 0}\nm = np.zeros((64, 64))\n");
    let t = Instant::now();
    let snap = ws.snapshot();
    let snap_ns = t.elapsed().as_nanos();
    let t = Instant::now();
    let mut forks: Vec<SandboxWorkspace> = (0..20).map(|_| snap.fork()).collect();
    let fork_ns = t.elapsed().as_nanos() / 20;
    println!("snapshot: {snap_ns} ns, fork: {fork_ns} ns each (1000-int list, dict, 64x64 tensor, 1 file)");
    for (i, f) in forks.iter_mut().enumerate() {
        ok(
            f,
            &format!(
                "xs[0] = {i}\nxs.append({i})\nd[\"n\"] = {i}\nd[\"k{i}\"] = {i}\nm[0, 0] = {i}.0\nwith open(\"shared.txt\", \"w\") as fh: fh.write(\"fork {i}\")\nwith open(\"own{i}.txt\", \"w\") as fh: fh.write(\"{i}\")"
            ),
        );
    }
    for (i, f) in forks.iter_mut().enumerate() {
        let r = result(f, "[xs[0], len(xs), xs[-1], d[\"n\"], len(d), float(m[0, 0]), float(np.sum(m))]");
        assert_eq!(r, format!("[{i}, 1001, {i}, {i}, 2, {i}.0, {i}.0]"));
        assert_eq!(file(f, "shared.txt"), Some(format!("fork {i}")));
        assert_eq!(f.virtual_fs().files().count(), 2);
    }
    for (state, name) in [(snap.fork(), "snapshot"), (std::mem::replace(&mut ws, python()), "original")] {
        let mut state = state;
        assert_eq!(result(&mut state, "[xs[0], len(xs), d[\"n\"], len(d), float(np.sum(m))]"), "[0, 1000, 0, 1, 0.0]", "{name}");
        assert_eq!(file(&state, "shared.txt").as_deref(), Some("base"), "{name}");
        assert_eq!(state.virtual_fs().files().count(), 1, "{name}");
    }
    assert!(snap_ns < 1_000_000 && fork_ns < 1_000_000, "snapshot {snap_ns} ns, fork {fork_ns} ns");
}

#[test]
fn restore_rewinds_variables_definitions_and_files() {
    let mut ws = python();
    ok(&mut ws, "xs = [1]\nwith open(\"a.txt\", \"w\") as f: f.write(\"one\")");
    let cp = ws.snapshot();
    ok(&mut ws, "xs.append(2)\ny = 5\ndef g(): return 9\nwith open(\"a.txt\", \"w\") as f: f.write(\"two\")\nwith open(\"b.txt\", \"w\") as f: f.write(\"new\")");
    assert_eq!(ws.variables(), vec!["xs", "f", "y"]);
    ws.restore(&cp);
    assert_eq!(ws.variables(), vec!["xs", "f"]);
    assert!(ws.definitions().is_empty());
    assert_eq!(json(&ws.get("xs")), "[1]");
    assert_eq!(file(&ws, "a.txt").as_deref(), Some("one"));
    assert_eq!(file(&ws, "b.txt"), None);
    // The workspace goes on from the restored state; the snapshot can be restored again.
    assert_eq!(result(&mut ws, "xs.append(3)\nxs"), "[1, 3]");
    ws.restore(&cp);
    assert_eq!(result(&mut ws, "xs"), "[1]");
}

#[test]
fn reset_returns_to_the_mounted_state() {
    let mut ws = python();
    ok(&mut ws, "import numpy as np\nrows = csv.read_dicts(\"data.csv\")\nwith open(\"x.txt\", \"w\") as f: f.write(\"x\")");
    ws.reset();
    assert!(ws.variables().is_empty());
    assert_eq!(ws.turns(), 0);
    assert_eq!(file(&ws, "x.txt"), None);
    assert!(file(&ws, "data.csv").is_some());
    let r = ws.eval("len(rows)");
    assert!(!r.ok);
}

#[test]
fn yukon_workspace_from_policy() {
    let mut ws = SandboxWorkspace::new(SandboxPolicy::strict());
    ok(&mut ws, "let base = 10\nfn add(x: int) -> int\n    return x + base\nend\n");
    assert_eq!(result(&mut ws, "add(5)"), "15");
    // A top-level `let` of a kept name starts a new variable (kept functions see it).
    assert_eq!(result(&mut ws, "let base = 20\nadd(5)"), "25");
    assert_eq!(result(&mut ws, "base"), "20");
}

// ---------------------------------------------------------------------------------------------
// Python classes across turns

const COUNTER: &str = "class Counter:\n    def __init__(self, start: int = 0):\n        self.count = start\n        self.history = []\n    def inc(self, n: int = 1) -> int:\n        self.count += n\n        self.history.append(n)\n        return self.count\n    def value(self) -> int:\n        return self.count\n";

#[test]
fn python_class_instances_persist_snapshot_and_fork() {
    let mut ws = python();
    ok(&mut ws, &format!("{COUNTER}c = Counter(10)\nc.inc()\n"));
    assert_eq!(ws.variables(), vec!["c"]);
    assert_eq!(ws.definitions(), vec!["Counter"]);
    // A later turn calls methods of a kept instance and builds new instances.
    assert_eq!(result(&mut ws, "c.inc(5)\nd = Counter(1)\nd.inc(2)\n[c.value(), d.value(), c.history]"), "[16, 3, [1, 5]]");
    let snap = ws.snapshot();
    let mut a = snap.fork();
    let mut b = snap.fork();
    ok(&mut a, "c.inc(100)\nlog = c.history");
    ok(&mut b, "for i in range(3):\n    c.inc(i)\n");
    assert_eq!(result(&mut a, "[c.value(), len(log)]"), "[116, 3]");
    assert_eq!(result(&mut b, "[c.value(), c.history]"), "[19, [1, 5, 0, 1, 2]]");
    // Neither fork touched the snapshot or the original workspace.
    assert_eq!(result(&mut ws, "[c.value(), d.value(), len(c.history)]"), "[16, 3, 2]");
    assert_eq!(result(&mut snap.fork(), "c.value()"), "16");
    // Two names for one object stay one object across turns, snapshots and forks.
    ok(&mut ws, "e = c");
    ok(&mut ws, "e.inc(1000)");
    assert_eq!(result(&mut ws, "[c.value(), e.value(), c is e]"), "[1016, 1016, true]");
    assert_eq!(result(&mut ws.snapshot().fork(), "e.inc(-1000)\n[c.value(), c is e]"), "[16, true]");
    // A failed turn rolls back an object it changed.
    fails(&mut ws, "c.inc(1)\nx = 1 / 0", "R201");
    assert_eq!(result(&mut ws, "c.value()"), "1016");
}

#[test]
fn redefining_a_python_class_replaces_its_methods() {
    let mut ws = python();
    ok(&mut ws, &format!("{COUNTER}c = Counter(2)\n"));
    // As in Python: the name now means the new class, and old instances keep the old one.
    ok(&mut ws, "class Counter:\n    def __init__(self, label: str):\n        self.label = label\n        self.hits = 0\n    def hit(self):\n        self.hits += 1\nk = Counter(\"spud\")\nk.hit()\nk.hit()\n");
    assert_eq!(ws.definitions(), vec!["Counter"]);
    assert_eq!(result(&mut ws, "[k.label, k.hits]"), "[\"spud\", 2]");
    assert_eq!(result(&mut ws, "[c.inc(), isinstance(c, Counter), hasattr(k, 'inc')]"), "[3, false, false]");
}
