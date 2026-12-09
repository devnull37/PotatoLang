//! Phase 2: the Python 3 dialect. Standard Python syntax runs on the same checker, VM, JIT
//! and capability sandbox as Yukon, with the same budgets and line-accurate diagnostics.
use potatolang::py_dialect::{self, check_source_with_dialect, Dialect};
use potatolang::sandbox::{ExecutionReceipt, Sandbox, SandboxPolicy, SessionStep};
use ptl_rt::Value;
use std::time::Duration;

// The metering allocator makes memory budgets measure the live heap.
#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

fn lowered(src: &str) -> String {
    match py_dialect::lower(src, "t.py") {
        Ok(l) => l.text,
        Err(d) => format!("<parse errors: {:?}>", d.iter().map(|d| format!("{} {}", d.code, d.msg)).collect::<Vec<_>>()),
    }
}

fn py(src: &str) -> ExecutionReceipt {
    Sandbox::strict_python().eval(src)
}

fn code(r: &ExecutionReceipt) -> &str {
    r.error.as_ref().map_or("", |e| e.code.as_str())
}

/// Run and expect success; on failure show the receipt and the lowered Yukon text.
#[track_caller]
fn ok(src: &str) -> ExecutionReceipt {
    let r = py(src);
    assert!(r.ok, "program failed: {}\n--- lowered ---\n{}", r.to_json(), lowered(src));
    r
}

#[track_caller]
fn out(src: &str, expected: &str) {
    let r = ok(src);
    assert_eq!(r.stdout, expected, "--- lowered ---\n{}", lowered(src));
}

#[track_caller]
fn fault(src: &str, expected: &str) -> ExecutionReceipt {
    let r = py(src);
    assert!(!r.ok, "expected {expected}, the program succeeded: {}\n{}", r.to_json(), lowered(src));
    assert_eq!(code(&r), expected, "{}\n--- lowered ---\n{}", r.to_json(), lowered(src));
    let exit = if matches!(expected, "R223" | "R224" | "R225" | "R226") { 4 } else { 1 };
    assert_eq!(r.exit_code, exit, "{}", r.to_json());
    r
}

// ---------------------------------------------------------------------------------------------
// the dialect API

#[test]
fn dialect_api_defaults_to_yukon() {
    assert_eq!(Dialect::default(), Dialect::Yukon);
    assert_eq!(SandboxPolicy::strict().dialect, Dialect::Yukon);
    assert_eq!(SandboxPolicy::default().dialect, Dialect::Yukon);
    assert_eq!(SandboxPolicy::strict_python().dialect, Dialect::Python);
    assert_eq!(SandboxPolicy::strict().with_dialect(Dialect::Python), SandboxPolicy::strict_python());
    assert_eq!(Sandbox::strict_python().policy().dialect, Dialect::Python);
    assert_eq!(Dialect::parse("py"), Some(Dialect::Python));
    assert_eq!(Dialect::for_path("agent.py"), Dialect::Python);
    assert_eq!(Dialect::for_path("main.ptl"), Dialect::Yukon);
    // Yukon stays the default and stays strict: Python-only syntax is not accepted there.
    let r = Sandbox::strict().eval("x = 1\nprint(x)\n");
    assert!(!r.ok);
    let r = Sandbox::strict().eval("var x = 1\nx += 1\nprint(x)\n");
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.stdout, "2\n");
}

// ---------------------------------------------------------------------------------------------
// syntax

#[test]
fn def_and_indentation_blocks() {
    out(
        r#"
def classify(n: int) -> str:
    if n < 0:
        return "negative"
    elif n == 0:
        return "zero"
    else:
        if n % 2 == 0:
            return "even"
        return "odd"

def total(xs):
    s = 0
    for x in xs:
        if x > 0:
            s += x
    return s

for v in [-2, 0, 3, 4]:
    print(v, classify(v))
print(total([1, -1, 2, 3]))
"#,
        "-2 negative\n0 zero\n3 odd\n4 even\n6\n",
    );
}

#[test]
fn one_line_suites_and_pass() {
    out(
        "def fact(n):\n    if n == 0: return 1\n    return n * fact(n - 1)\n\nn = 3\nwhile n > 0: n -= 1\nfor i in range(3): pass\nif True: print(fact(5)); print(n)\nclass_ = 1\npass\n",
        "120\n0\n",
    );
}

#[test]
fn string_literal_forms() {
    out(
        r#"name = 'spud'
quote = "it's"
block = """two
lines"""
other = '''single "triple"'''
raw = r"C:\temp\new"
n = 3
print(f'{name} x{n}', f"{quote}!", block, other)
print(raw, len(raw))
print('a' + "b", f"{n * 2:>4}|")
"#,
        "spud x3 it's! two\nlines single \"triple\"\nC:\\temp\\new 11\nab    6|\n",
    );
}

#[test]
fn multi_line_expressions_and_comments() {
    out(
        r#"# a comment
prices = {
    "apple": 3,   # trailing comment
    "pear": 5,
}
items = [
    1,
    2,
    3,
]
total = sum(
    prices[k]
    for k in prices
) + \
    len(items)
print(total, max(items,
                 key=lambda x: -x))
"#,
        "11 1\n",
    );
}

#[test]
fn bare_assignment_rebinding_and_loop_reuse() {
    out(
        r#"x = 1
x = 2
x = x * 10
count = 0
for i in range(3):
    count += i
for i in range(4):
    count += i
for item in ["a", "b"]:
    last = item
print(x, count, i, last)
for _ in range(2):
    for _ in range(2):
        count += 1
print(count)
words = ["a", "bb"]
for line in words:
    line = line.upper()
    print(line)
"#,
        "20 9 3 b\n13\nA\nBB\n",
    );
}

#[test]
fn mutated_parameters_need_no_var() {
    out(
        r#"def add_all(xs, extra):
    for e in extra:
        xs.append(e)
    return xs

def collatz(n: int) -> int:
    steps = 0
    while n != 1:
        n = n // 2 if n % 2 == 0 else 3 * n + 1
        steps += 1
    return steps

def bump(d, k):
    d[k] = d.get(k, 0) + 1
    return d

print(add_all([1], [2, 3]), collatz(27), bump({}, "a"))
"#,
        "[1, 2, 3] 111 {'a': 1}\n",
    );
}

#[test]
fn tuple_unpacking_and_chained_assignment() {
    out(
        r#"a, b = 1, 2
a, b = b, a
q, r = divmod(17, 5)
pair = (10, 20)
lo, hi = pair
lo, mid = 5, 7
x = y = 4
for i, (k, v) in enumerate([("a", 1), ("b", 2)]):
    print(i, k, v)
print(a, b, q, r, lo, mid, hi, x, y)
"#,
        "0 a 1\n1 b 2\n2 1 3 2 5 7 20 4 4\n",
    );
}

#[test]
fn annotations_and_dataclass_records() {
    out(
        r#"from dataclasses import dataclass
from typing import List, Optional

@dataclass
class Point:
    x: float
    y: float

def norm2(p: Point) -> float:
    return p.x * p.x + p.y * p.y

def first(xs: List[int]) -> Optional[int]:
    if len(xs) == 0:
        return None
    return xs[0]

limit: int = 10
names: list[str] = []
names.append("ok")
p = Point(3.0, 4.0)
print(norm2(p), first([7, 8]), first([]), limit, names)
"#,
        "25.0 7 None 10 ['ok']\n",
    );
}

#[test]
fn names_used_after_branches_are_hoisted() {
    out(
        r#"def label(n):
    if n % 2 == 0:
        kind = "even"
    else:
        kind = "odd"
    return kind

for n in range(2):
    if n == 0:
        msg = "start"
    else:
        msg = "next"
    print(n, msg, label(n))
print(msg)
"#,
        "0 start even\n1 next odd\nnext\n",
    );
}

// ---------------------------------------------------------------------------------------------
// truthiness and optional values

#[test]
fn python_truthiness_in_conditions() {
    out(
        r#"items = [3, 0, 5]
name = ""
count = 3
d = {}
if items:
    print("has items")
if not name:
    print("no name")
while count:
    count -= 1
if not d:
    print("empty dict")
nonzero = [x for x in items if x]
label = "some" if items else "none"
assert items, "items must not be empty"
s = set()
print(nonzero, label, count, "set" if s else "no set", 0.0 if 0.0 else 1.5)
x = 0
if x or items:
    print("or works")
if items and not name:
    print("and works")
"#,
        "has items\nno name\nempty dict\n[3, 5] some 0 no set 1.5\nor works\nand works\n",
    );
}

#[test]
fn optional_values_and_widening() {
    out(
        r#"import re

def find_num(s: str):
    m = re.search(r"[0-9]+", s)
    if m is not None:
        return int(m)
    return -1

def first_word(s):
    m = re.match(r"[a-z]+", s)
    if m:
        return m.group(0)
    return "?"

stock = {"apple": 3}
best = None
for v in [3, 9, 4]:
    if best is None or v > best:
        best = v
total = 0
total += 0.5
print(find_num("abc 42 x"), find_num("none"), first_word("spud!"), first_word("42"))
print(stock.get("kiwi", 0), stock.get("apple", 0), best, total)
"#,
        "42 -1 spud ?\n0 3 9 0.5\n",
    );
}

// ---------------------------------------------------------------------------------------------
// imports

#[test]
fn standard_imports_json_math() {
    out(
        r#"import json
import math
import math as m
from math import sqrt, pi, floor
data = json.loads('{"a": [1, 2], "b": "x"}')
print(data["a"], json.dumps({"k": 1}))
print(sqrt(16.0), round(pi, 2), m.floor(2.7), floor(3.9), math.gcd(12, 18), math.e > 2.7)
"#,
        "[1, 2] {\"k\": 1}\n4.0 3.14 2 3 6 True\n",
    );
}

#[test]
fn standard_imports_re_csv_random_time_hashlib() {
    let r = ok(r#"import re, csv, random, time, hashlib, base64
from re import findall
random.seed(1)
a = random.randint(1, 100)
random.seed(1)
b = random.randint(1, 100)
rows = csv.loads("x,y\n1,2\n")
print(findall(r"\d+", "a1b22"), re.sub(r"\s+", " ", "a   b"), a == b, rows[1])
print(hashlib.sha256("spud")[:8], base64.b64encode("hi"), time.time() > 0)
"#);
    assert!(r.stdout.starts_with("['1', '22'] a b True ['1', '2']\n"), "{}", r.stdout);
}

#[test]
fn numpy_maps_onto_builtin_tensors() {
    out(
        r#"import numpy as np
a = np.array([[1.0, 2.0], [3.0, 4.0]])
z = np.zeros((3, 3))
o = np.ones((2, 2))
print(z.shape, np.sum(a), np.mean(a), np.max(a))
print(a @ o)
print(np.dot(a, o), np.matmul(a, a).shape)
r = np.random.randn(2, 3)
print(r.shape, np.arange(4), a.reshape(4).shape, np.reshape(a, (4, 1)).shape)
print(np.sqrt(np.array([4.0, 9.0])), np.exp(np.zeros(2)), np.abs(np.array([-1.0])))
"#,
        "(3, 3) 10.0 2.5 4.0\ntensor([[3.0, 3.0], [7.0, 7.0]], f32)\ntensor([[3.0, 3.0], [7.0, 7.0]], f32) (2, 2)\n(2, 3) tensor([0, 1, 2, 3], i64) (4,) (4, 1)\ntensor([2.0, 3.0], f32) tensor([1.0, 1.0], f32) tensor([1.0], f32)\n",
    );
}

// ---------------------------------------------------------------------------------------------
// tools

#[test]
fn tools_sugar_calls_sync_host_tools() {
    let mut sb = Sandbox::strict_python();
    sb.register_tool("get_price", |args, _| match args.first() {
        Some(Value::Int(id)) => Ok(Value::Int(id * 10)),
        _ => Err("bad id".into()),
    });
    let r = sb.eval(
        r#"total = 0
for item_id in [1, 2, 3]:
    price = tools.get_price(item_id)
    total += price
same = tool_call("get_price", 4)
print(total, same)
total
"#,
    );
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.stdout, "60 40\n");
    assert_eq!(r.result_json, "60");
    assert_eq!(r.tool_calls.len(), 4);
    // Keyword-only calls pass one JSON object (the MCP argument shape); no-argument calls work.
    sb.register_tool("weather", |args, _| match args {
        [Value::Dict(d)] => Ok(Value::str(&format!("{} {}", ptl_rt::fmt::str(d.get(&Value::str("city")).ok().flatten().unwrap_or(&Value::None)), args.len()))),
        _ => Err(format!("expected one dict, got {args:?}")),
    });
    sb.register_tool("ping", |args, _| Ok(Value::Int(args.len() as i64)));
    let r = sb.eval("w = tools.weather(city=\"Paris\", units=\"C\")\nprint(w, tools.ping())\n");
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.stdout, "Paris 1 0\n");
}

#[test]
fn tools_sugar_suspends_and_resumes_sessions() {
    let mut sb = Sandbox::strict_python();
    let mut s = sb
        .start_session(
            r#"user = tools.fetch_user(42)
orders = tools.fetch_orders(user["id"])
if orders:
    summary = f"{user['name']}: {len(orders)} orders"
else:
    summary = "none"
summary
"#,
        )
        .unwrap_or_else(|r| panic!("{}", r.to_json()));
    let SessionStep::Suspended { tool_name, args, .. } = s.step() else { panic!("expected a suspension") };
    assert_eq!(tool_name, "fetch_user");
    assert_eq!(args, vec![Value::Int(42)]);
    let user = ptl_rt::builtins::json::loads(r#"{"id": 7, "name": "Ada"}"#).unwrap();
    let SessionStep::Suspended { tool_name, args, .. } = s.resume(user) else { panic!("expected a second suspension") };
    assert_eq!(tool_name, "fetch_orders");
    assert_eq!(args, vec![Value::Int(7)]);
    let SessionStep::Completed(r) = s.resume(Value::list(vec![Value::Int(1), Value::Int(2)])) else { panic!("expected completion") };
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.result_json, "\"Ada: 2 orders\"");
    assert_eq!(r.tool_calls.len(), 2);
    assert!(r.tool_calls.iter().all(|c| c.suspended));
}

// ---------------------------------------------------------------------------------------------
// JIT

#[test]
fn typed_python_def_runs_on_the_jit() {
    let src = r#"def sum_squares(n: int) -> int:
    total = 0
    for i in range(n):
        total += i * i
    return total

def countdown(n: int) -> int:
    steps = 0
    while n:
        n -= 1
        steps += 1
    return steps

result = sum_squares(1000) + countdown(10)
print(result)
"#;
    let r = ok(src);
    assert_eq!(r.stdout, "332833510\n");
    assert!(r.native_calls >= 1, "expected native calls: {}\n{}", r.to_json(), lowered(src));
}

#[test]
fn jit_infinite_loop_in_python_stops_on_fuel_and_time() {
    let src = "def spin(n: int) -> int:\n    while True:\n        n += 1\n    return n\n\nspin(0)\n";
    let r = fault(src, "R223");
    assert!(r.native_calls >= 1 || r.fuel_used > 0, "{}", r.to_json());
    let policy = SandboxPolicy::strict_python().with_fuel(None).with_timeout(Some(Duration::from_millis(300)));
    let started = std::time::Instant::now();
    let r = Sandbox::new(policy).eval(src);
    assert_eq!(code(&r), "R225", "{}", r.to_json());
    assert!(started.elapsed() < Duration::from_secs(10));
}

// ---------------------------------------------------------------------------------------------
// security

#[test]
fn effectful_imports_hit_the_capability_gate() {
    let r = fault("import os\nprint(os.listdir(\"/\"))\n", "R222");
    assert!(r.capabilities_denied.iter().any(|d| d.starts_with("filesystem:")), "{:?}", r.capabilities_denied);
    let r = fault("import subprocess\nsubprocess.run([\"id\"])\n", "R222");
    assert!(r.capabilities_denied.iter().any(|d| d.starts_with("subprocess:")), "{:?}", r.capabilities_denied);
    let r = fault("import requests\nr = requests.get(\"https://example.com\")\nprint(r)\n", "R222");
    assert!(r.capabilities_denied.iter().any(|d| d.starts_with("network:")), "{:?}", r.capabilities_denied);
    fault("from os import listdir\nprint(listdir(\"/etc\"))\n", "R222");
    fault("import os.path\nprint(os.path.exists(\"/etc/passwd\"))\n", "R222");
    fault("import shutil\nshutil.rmtree(\"/tmp/x\")\n", "R222");
    fault("import os\nprint(os.environ)\n", "R222");
    fault("print(open(\"/etc/passwd\").read())\n", "E105");
}

#[test]
fn budgets_apply_to_python_programs() {
    fault("while True: pass\n", "R223");
    fault("x = \"a\" * 100000000\nprint(len(x))\n", "R224");
    fault("while True:\n    print(\"flood\" * 100)\n", "R226");
}

// ---------------------------------------------------------------------------------------------
// try / except

#[test]
fn try_except_catches_ordinary_runtime_faults() {
    out(
        r#"def safe_div(a, b):
    try:
        return a // b
    except ZeroDivisionError:
        return -1

def lookup(d, k):
    try:
        v = d[k]
    except KeyError as e:
        v = 0
    return v

def parse(s):
    try:
        n = int(s)
    except ValueError:
        n = None
    return n

def pick(xs, i):
    try:
        return str(xs[i])
    except (IndexError, KeyError) as err:
        return f"bad index: {err}"

print(safe_div(7, 2), safe_div(1, 0), lookup({"a": 1}, "a"), lookup({}, "b"))
print(parse("12"), parse("x"))
print(pick([1], 5)[:9])
try:
    x = 1 / 0
except Exception as e:
    print("caught", len(e) > 0)
"#,
        "3 -1 1 0\n12 None\nbad index\ncaught True\n",
    )
}

#[test]
fn try_except_raise_finally_and_loops() {
    out(
        r#"def check(n):
    if n < 0:
        raise ValueError(f"negative: {n}")
    return n

results = []
for v in [1, -2, 3]:
    try:
        results.append(str(check(v)))
    except ValueError as e:
        results.append(str(e))
    finally:
        results.append("done")
print(results)

attempts = 0
while True:
    attempts += 1
    try:
        if attempts < 3:
            x = [1][attempts]
        break
    except IndexError:
        continue
print("attempts", attempts)

try:
    raise KeyError("missing")
except ValueError:
    print("wrong handler")
except KeyError as e:
    print("key handler", e)
except Exception:
    print("generic")

def div(a: int, b: int) -> int:
    return a // b

def safe(a: int, b: int) -> int:
    try:
        return div(a, b)
    except ZeroDivisionError:
        return -1

print(safe(6, 3), safe(1, 0))

def nested():
    try:
        try:
            return 1 // 0
        except KeyError:
            return -1
    except ZeroDivisionError:
        return -2
print(nested())
"#,
        "['1', 'done', 'negative: -2', 'done', '3', 'done']\nattempts 3\nkey handler missing\n2 -1\n-2\n",
    );
}

#[test]
fn try_except_never_swallows_sandbox_faults() {
    // R222 capability denied: `except Exception` and bare `except` must not hide it.
    let r = fault("import os\ntry:\n    print(os.listdir(\"/\"))\nexcept Exception:\n    print(\"swallowed\")\n", "R222");
    assert!(!r.stdout.contains("swallowed"));
    fault("import subprocess\ntry:\n    subprocess.run([\"id\"])\nexcept:\n    pass\nprint(\"after\")\n", "R222");
    // R223 fuel, inside a try at module level and in a function.
    fault("try:\n    while True:\n        pass\nexcept Exception:\n    print(\"swallowed\")\n", "R223");
    fault("def spin():\n    n = 0\n    while True:\n        n += 1\n\ntry:\n    spin()\nexcept:\n    pass\nprint(\"after\")\n", "R223");
    // R224 memory, R226 output.
    fault("try:\n    x = \"a\" * 100000000\nexcept Exception:\n    x = \"\"\nprint(len(x))\n", "R224");
    fault("try:\n    while True:\n        print(\"flood\" * 100)\nexcept Exception:\n    pass\n", "R226");
    // R225 wall time (no fuel limit).
    let policy = SandboxPolicy::strict_python().with_fuel(None).with_timeout(Some(Duration::from_millis(200)));
    let r = Sandbox::new(policy).eval("try:\n    while True:\n        pass\nexcept Exception:\n    pass\nprint(\"after\")\n");
    assert_eq!(code(&r), "R225", "{}", r.to_json());
    assert!(!r.stdout.contains("after"));
    // A handler loop cannot outrun the fuel budget either.
    let r = Sandbox::new(SandboxPolicy::strict_python().with_fuel(Some(20_000)))
        .eval("while True:\n    try:\n        x = 1 // 0\n    except ZeroDivisionError:\n        pass\n");
    assert_eq!(code(&r), "R223", "{}", r.to_json());
}

#[test]
fn yukon_fails_cannot_hide_sandbox_faults() {
    // `fails` belongs to tests; in a sandboxed Yukon program it cannot swallow R222.
    let r = Sandbox::strict().eval("let hidden = fails(os.listdir(\"/\"), \"R222\")\nprint(hidden)\n");
    assert!(!r.ok, "{}", r.to_json());
    assert!(!r.stdout.contains("True"), "{}", r.to_json());
    assert!(r.capabilities_denied.iter().any(|d| d.starts_with("filesystem:")), "{}", r.to_json());
    let r = Sandbox::strict().eval("fn spin() -> int\n    var n = 0\n    while True\n        n += 1\n    end\n    return n\nend\nlet hidden = fails(spin(), \"R223\")\nprint(hidden)\n");
    assert!(!r.ok, "{}", r.to_json());
    assert_eq!(code(&r), "R223", "{}", r.to_json());
}

// ---------------------------------------------------------------------------------------------
// diagnostics

#[test]
fn runtime_errors_report_python_lines() {
    let src = "def f(xs):\n    return xs[10]\n\nitems = [1, 2]\nprint(f(items))\n";
    let r = fault(src, "R205");
    assert_eq!(r.error.as_ref().unwrap().line, 2, "{}", r.to_json());
    let src = "x = 1\ny = 2\n\n# comment\nz = x // (y - 2)\nprint(z)\n";
    let r = fault(src, "R201");
    let e = r.error.as_ref().unwrap();
    assert_eq!((e.line, e.col), (5, 5), "{}", r.to_json());
    let src = "import os\n\n\nfiles = os.listdir(\"/\")\n";
    let r = fault(src, "R222");
    assert_eq!(r.error.as_ref().unwrap().line, 4, "{}", r.to_json());
}

#[test]
fn static_errors_report_python_lines_and_json() {
    let src = "def add(a: int, b: int) -> int:\n    return a + b\n\n\nprint(add(1, \"two\"))\n";
    let r = py(src);
    assert!(!r.ok);
    assert_eq!(r.error.as_ref().unwrap().line, 5, "{}", r.to_json());
    let diags = check_source_with_dialect(src, "agent.py", Dialect::Python);
    let e = diags.iter().find(|d| d.is_error()).expect("an error");
    let at = e.at.as_ref().unwrap();
    assert_eq!((at.file.as_str(), at.line), ("agent.py", 5));
    assert_eq!(e.src.as_deref(), Some("print(add(1, \"two\"))"));
    let json = e.to_json();
    assert!(json.contains("\"agent.py:5:"), "{json}");
    // Syntax errors come straight from the Python front end.
    let diags = check_source_with_dialect("x = 1\nif x\n    print(x)\n", "bad.py", Dialect::Python);
    let e = diags.iter().find(|d| d.is_error()).expect("a syntax error");
    assert_eq!(e.at.as_ref().unwrap().line, 2);
    // A clean program has no errors (and no Yukon-only style warnings).
    let diags = check_source_with_dialect("items = []\nif not items:\n    items.append(1)\nprint(items)\n", "ok.py", Dialect::Python);
    assert!(diags.iter().all(|d| !d.is_error()), "{:?}", diags);
    assert!(diags.iter().all(|d| !d.code.starts_with("W51")), "{:?}", diags);
    // Yukon dialect checks are unchanged.
    let diags = check_source_with_dialect("let x = 1\nx = 2\n", "main.ptl", Dialect::Yukon);
    assert!(diags.iter().any(|d| d.code == "E107"));
}

#[test]
fn unsupported_python_gets_a_clear_error() {
    for (src, line) in [
        ("x = 1\nclass A:\n    def f(self):\n        return 1\n", 2),
        ("with open('f') as fh:\n    pass\n", 1),
        ("def f():\n    def g():\n        return 1\n    return g()\n", 2),
        ("import collections\n", 1),
        ("x = 0\ndef f():\n    global x\n    x = 1\n", 3),
    ] {
        let r = py(src);
        assert!(!r.ok, "{src}");
        let e = r.error.as_ref().unwrap();
        assert_eq!(e.line, line, "{src}: {}", r.to_json());
    }
}

#[test]
fn result_capture_and_inputs_work_in_python() {
    let mut sb = Sandbox::new(SandboxPolicy::strict_python()).with_input("ids", Value::list(vec![Value::Int(2), Value::Int(3)]));
    let r = sb.eval("total = 0\nfor i in ids:\n    total += i * i\ntotal\n");
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.result_json, "13");
    let r = sb.eval("xs = [i for i in ids]\nresult = {\"n\": len(xs)}\n");
    assert!(r.ok, "{}", r.to_json());
    assert_eq!(r.result_json, "{\"n\": 2}");
}

// ---------------------------------------------------------------------------------------------
// compiled Python programs

/// The receipt without the fields that measure time or the heap.
fn comparable(r: &ExecutionReceipt) -> String {
    let mut r = r.clone();
    r.elapsed_ms = 0.0;
    r.memory_peak_bytes = 0;
    format!("{} {:?}", r.to_json(), r.files)
}

const CSV_JSON: &str = r#"import json

rows = csv.read_dicts("data/sales.csv")
totals = {}
counts = {}
for row in rows:
    qty = int(row["qty"])
    if row["status"] != "paid" or qty < 2:
        continue
    region = row["region"]
    amount = qty * float(row["price"])
    totals[region] = totals.get(region, 0.0) + amount
    counts[region] = counts.get(region, 0) + 1

events = json.loads(read_file("data/events.json"))
clicks = 0
for e in events:
    if e["kind"] == "click" and e["ms"] < 500:
        clicks += 1

summary = {}
for region in sorted(totals):
    summary[region] = {"orders": counts[region], "revenue": round(totals[region], 2)}
print(json.dumps({"regions": summary, "fast_clicks": clicks}))
"#;

fn data_sandbox(csv: &str, events: &str) -> Sandbox {
    Sandbox::strict_python().with_read_only_file("data/sales.csv", csv.as_bytes().to_vec()).with_read_only_file("data/events.json", events.as_bytes().to_vec())
}

#[test]
fn compiled_python_matches_eval_and_reads_new_files() {
    let csv = "order_id,region,status,qty,price\n1,north,paid,3,2.50\n2,south,paid,1,9.99\n3,north,refunded,5,1.00\n4,\"south\",paid,2,\"1,000.5\"\n";
    let csv = csv.replace("\"1,000.5\"", "1000.5");
    let events = r#"[{"id": 1, "kind": "click", "ms": 120}, {"id": 2, "kind": "view", "ms": 10}, {"id": 3, "kind": "click", "ms": 900}, {"id": 4, "kind": "click", "ms": 3}]"#;
    let mut sb = data_sandbox(&csv, events);
    let want = sb.eval(CSV_JSON);
    assert!(want.ok, "{}", want.to_json());
    assert_eq!(want.stdout, "{\"regions\": {\"north\": {\"orders\": 1, \"revenue\": 7.5}, \"south\": {\"orders\": 1, \"revenue\": 2001.0}}, \"fast_clicks\": 2}\n");
    let p = sb.compile(CSV_JSON).unwrap();
    for _ in 0..3 {
        assert_eq!(comparable(&sb.eval_compiled(&p)), comparable(&want));
    }
    // The same compiled program over other files (another sandbox, another thread).
    let p2 = p.clone();
    let out = std::thread::spawn(move || data_sandbox("order_id,region,status,qty,price\n9,west,paid,4,0.25\n", "[]").eval_compiled(&p2).stdout)
        .join()
        .unwrap();
    assert_eq!(out, "{\"regions\": {\"west\": {\"orders\": 1, \"revenue\": 1.0}}, \"fast_clicks\": 0}\n");
}

#[test]
fn compiled_python_keeps_repairs_capture_and_budgets() {
    // Truthiness and None widening are repaired once, at compile time.
    let src = "def first(xs):\n    if xs:\n        return xs[0]\n    return None\n\nbest = None\nfor x in [3, 1, 2]:\n    if best is None or x < best:\n        best = x\nnames = []\nif not names:\n    names.append(\"spud\")\nprint(first([7, 8]), best, names)\nlen(names) * 10\n";
    let mut sb = Sandbox::strict_python();
    let want = sb.eval(src);
    assert!(want.ok, "{}", want.to_json());
    assert_eq!(want.result_json, "10");
    let p = sb.compile(src).unwrap();
    assert_eq!(comparable(&sb.eval_compiled(&p)), comparable(&want));
    // Budgets of the running sandbox apply.
    let spin = sb.compile("def spin(n: int) -> int:\n    while True:\n        n = (n + 1) % 1000\n    return n\n\nprint(spin(0))\n").unwrap();
    let mut tight = Sandbox::new(SandboxPolicy::strict_python().with_fuel(Some(10_000)));
    let r = tight.eval_compiled(&spin);
    assert_eq!(code(&r), "R223", "{}", r.to_json());
    assert!(r.native_calls >= 1);
    let mut timed = Sandbox::new(SandboxPolicy::strict_python().with_fuel(None).with_timeout(Some(Duration::from_millis(50))));
    assert_eq!(code(&timed.eval_compiled(&spin)), "R225");
    // A denied capability stays denied in every run, and try/except cannot hide it.
    let p = sb.compile("import os\ntry:\n    print(os.listdir(\"/\"))\nexcept Exception:\n    pass\nprint(\"escaped\")\n").unwrap();
    for _ in 0..2 {
        let r = sb.eval_compiled(&p);
        assert_eq!(code(&r), "R222");
        assert!(!r.stdout.contains("escaped"));
    }
    // Inputs: a compiled program follows the sandbox's current inputs.
    let mut sb = Sandbox::strict_python().with_input("n", Value::Int(4));
    let p = sb.compile("total = 0\nfor i in range(n):\n    total += i\ntotal\n").unwrap();
    assert_eq!(sb.eval_compiled(&p).result_json, "6");
    sb.set_input("n", Value::Int(5));
    assert_eq!(sb.eval_compiled(&p).result_json, "10");
}

#[test]
fn shared_compiled_python_runs_concurrently() {
    let p = Sandbox::strict_python()
        .compile("def score(n: int) -> int:\n    total = 0\n    for i in range(n):\n        total += (i * 31) % 17\n    return total\n\nwords = \"the quick brown fish jumps over the lazy potato\".split()\ncounts = {}\nfor w in words:\n    counts[w] = counts.get(w, 0) + 1\nprint(score(20000), len(counts))\n")
        .unwrap();
    let handles: Vec<_> = (0..3)
        .map(|_| {
            let p = p.clone();
            std::thread::spawn(move || {
                let mut sb = Sandbox::strict_python();
                (0..20).map(|_| sb.eval_compiled(&p)).filter(|r| r.ok && r.stdout == "160005 8\n").count()
            })
        })
        .collect();
    let ok: usize = handles.into_iter().map(|h| h.join().unwrap()).sum();
    assert_eq!(ok, 60);
}
