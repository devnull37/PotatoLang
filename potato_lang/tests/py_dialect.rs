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
        return int(m.group())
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
print(hashlib.sha256(b"spud").hexdigest()[:8], base64.b64encode(b"hi"), time.time() > 0)
"#);
    assert!(r.stdout.starts_with("['1', '22'] a b True ['1', '2']\n"), "{}", r.stdout);
}

#[test]
fn numpy_prints_and_computes_as_numpy() {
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
        "(3, 3) 10.0 2.5 4.0\n[[3. 3.]\n [7. 7.]]\n[[3. 3.]\n [7. 7.]] (2, 2)\n(2, 3) [0 1 2 3] (4,) (4, 1)\n[2. 3.] [1. 1.] [1.]\n",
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
    // open() goes through the virtual filesystem: host paths are denied at run time.
    fault("print(open(\"/etc/passwd\").read())\n", "R222");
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
    print("caught", len(str(e)) > 0)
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
        "['1', 'done', 'negative: -2', 'done', '3', 'done']\nattempts 3\nkey handler 'missing'\n2 -1\n-2\n",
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
    // the run stops where the operation fails; the check already flags the call
    assert_eq!(r.error.as_ref().unwrap().line, 2, "{}", r.to_json());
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
fn any_python_construct_runs() {
    for (src, stdout) in [
        ("class A(dict):\n    def f(self):\n        return len(self)\nprint(A(x=1).f())\n", "1\n"),
        ("import contextlib\n@contextlib.contextmanager\ndef lock():\n    print('in')\n    yield 5\n    print('out')\nwith lock() as v:\n    print(v)\n", "in\n5\nout\n"),
        ("if True:\n    def g():\n        return 1\nprint(g())\n", "1\n"),
        ("x = 0\ndef f():\n    global x\n    x = 1\nf()\nprint(x)\n", "1\n"),
        ("def f(xs):\n    out = []\n    def add(x):\n        out.append(x)\n        return x\n    return [add(x) for x in xs], out\nprint(f([1, 2]))\n", "([1, 2], [1, 2])\n"),
        ("def g(n):\n    for i in range(n):\n        r = yield i\n        if r: print('got', r)\nit = g(3)\nprint(next(it), it.send('x'), list(it))\n", "got x\n0 1 [2]\n"),
        ("import asyncio\nasync def f(x):\n    await asyncio.sleep(0)\n    return x * 2\nasync def main():\n    print(await asyncio.gather(f(1), f(2)))\nasyncio.run(main())\n", "[2, 4]\n"),
        ("match {'k': [1, 2, 3]}:\n    case {'k': [a, *rest]}:\n        print(a, rest)\n", "1 [2, 3]\n"),
        ("print(2 ** 100, (-7) // 2, 1j * 1j)\n", "1267650600228229401496703205376 -4 (-1+0j)\n"),
    ] {
        out(src, stdout);
    }
    // What needs the host is still refused, on its own line.
    let r = fault("x = 1\nimport socket\n", "R222");
    assert_eq!(r.error.as_ref().unwrap().line, 2, "{}", r.to_json());
    let r = fault("lock = 1\nwith lock:\n    pass\n", "R206");
    assert_eq!(r.error.as_ref().unwrap().line, 2, "{}", r.to_json());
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
    // both engines give the same result
    for (code, want) in [
        ("result = {\"mean\": 2.5}\nlog = []\nlog.append(\"done\")\n", "{\"mean\": 2.5}"),
        ("result = 4\nprint(result)\n", "4"),
        ("result = 4\nlen([1, 2])\n", "2"),
        ("[1.5, float(\"inf\")]\n", "\"[1.5, inf]\""),
        ("class A: pass\n[1.5, float(\"inf\")]\n", "\"[1.5, inf]\""),
        ("[\"Infinity\", 1.0]\n", "[\"Infinity\", 1.0]"),
        ("x = 1\nf\"got {x}\"\n", "\"got 1\""),
        ("x = 1\nx + 1\n\"text\"\n", "\"text\""),
    ] {
        let r = sb.eval(code);
        assert!(r.ok, "{}", r.to_json());
        assert_eq!(r.result_json, want, "{code}");
    }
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

// ---------------------------------------------------------------------------------------------
// Quality phase B: `with open`, value `or`/`and`, nested defs, stdlib modules, NumPy aliases

fn files_sandbox() -> Sandbox {
    Sandbox::strict_python()
        .with_read_only_file("notes.txt", b"line one\nline two\nline three\n".to_vec())
        .with_read_only_file("data/sales.csv", b"region,qty\nnorth,3\nsouth,5\n".to_vec())
        .with_read_only_file("cfg.json", br#"{"retries": 0, "name": "spud"}"#.to_vec())
}

#[track_caller]
fn files_out(src: &str, expected: &str) -> ExecutionReceipt {
    let r = files_sandbox().eval(src);
    assert!(r.ok, "program failed: {}\n--- lowered ---\n{}", r.to_json(), lowered(src));
    assert_eq!(r.stdout, expected, "--- lowered ---\n{}", lowered(src));
    r
}

#[test]
fn with_open_reads_virtual_files() {
    files_out(
        r#"import json, csv
with open("notes.txt") as f:
    text = f.read()
with open("notes.txt", "r", encoding="utf-8") as f:
    first = f.readline()
    rest = f.readlines()
with open("notes.txt") as f:
    for line in f:
        print(line.rstrip())
with open("notes.txt") as f:
    stripped = [l.strip() for l in f]
with open("cfg.json") as f:
    cfg = json.load(f)
with open("data/sales.csv", newline="") as f:
    rows = list(csv.DictReader(f))
with open("data/sales.csv") as f:
    reader = csv.reader(f)
    header = next(reader)
    body = [r for r in reader]
print(len(text), repr(first), rest, stripped)
print(cfg["name"], rows[1]["qty"], header, body)
"#,
        "line one\nline two\nline three\n29 'line one\\n' ['line two\\n', 'line three\\n'] ['line one', 'line two', 'line three']\nspud 5 ['region', 'qty'] [['north', '3'], ['south', '5']]\n",
    );
}

#[test]
fn with_open_writes_and_appends_virtual_files() {
    let r = files_out(
        r#"import json
with open("out/report.txt", "w") as f:
    f.write("total: 3\n")
    f.writelines(["a\n", "b\n"])
    print("done", 2, file=f)
with open("out/report.txt", "a") as f:
    f.write("appended\n")
with open("out/report.txt") as f:
    print(repr(f.read()))
with open("out/data.json", "w") as f:
    json.dump({"k": [1, 2]}, f)
print(read_file("out/data.json"))

def save(path, items):
    with open(path, "w") as f:
        for it in items:
            if it == "stop":
                return "stopped"
            f.write(it + ";")
    return "all"

print(save("out/a.txt", ["x", "stop", "y"]), read_file("out/a.txt"))
"#,
        "'total: 3\\na\\nb\\ndone 2\\nappended\\n'\n{\"k\": [1, 2]}\nstopped x;\n",
    );
    assert_eq!(r.virtual_files_written, vec!["out/a.txt".to_string(), "out/data.json".into(), "out/report.txt".into()], "{}", r.to_json());
}

#[test]
fn with_open_cannot_escape_the_virtual_filesystem() {
    // Host paths, read or write, are denied; try/except cannot hide it.
    let r = fault("with open(\"/etc/passwd\") as f:\n    print(f.read())\n", "R222");
    assert!(r.capabilities_denied.iter().any(|d| d.starts_with("filesystem:")), "{}", r.to_json());
    let r = fault("with open(\"/tmp/pwn\", \"w\") as f:\n    f.write(\"owned\")\nprint(\"after\")\n", "R222");
    assert!(!r.stdout.contains("after"));
    assert!(!std::path::Path::new("/tmp/pwn").exists());
    fault("with open(\"../escape.txt\", \"a\") as f:\n    f.write(\"x\")\n", "R222");
    fault("try:\n    with open(\"/etc/shadow\") as f:\n        x = f.read()\nexcept Exception:\n    print(\"swallowed\")\n", "R222");
    fault("data = open(\"/etc/hosts\").read()\n", "R222");
    // Read-only mounts stay read-only for "w" and "a" (denied when the file is opened).
    for mode in ["w", "a"] {
        let r = files_sandbox().eval(&format!("with open(\"notes.txt\", \"{mode}\") as f:\n    print(\"opened\")\n    f.write(\"x\")\n"));
        assert_eq!(code(&r), "R222", "{}", r.to_json());
        assert!(!r.stdout.contains("opened"), "{}", r.to_json());
    }
    // Contents count against the memory budget, reading and writing.
    let mut big = Sandbox::new(SandboxPolicy::strict_python().with_memory(Some(4 << 20))).with_read_only_file("big.txt", vec![b'a'; 6 << 20]);
    let r = big.eval("with open(\"big.txt\") as f:\n    s = f.read()\nprint(len(s))\n");
    assert_eq!(code(&r), "R224", "{}", r.to_json());
    let r = Sandbox::new(SandboxPolicy::strict_python().with_memory(Some(4 << 20)).with_fuel(Some(100_000_000)))
        .eval("with open(\"out.txt\", \"w\") as f:\n    for i in range(200000):\n        f.write(\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\")\n");
    assert_eq!(code(&r), "R224", "{}", r.to_json());
}

#[test]
fn value_or_and_return_operands_and_short_circuit() {
    out(
        r#"calls = []
def f(x):
    calls.append(x)
    return x

rows = [{"name": "ann"}, {"name": ""}, {}]
names = [r.get("name") or "unknown" for r in rows]
y = f(0) or f(5)
z = f(3) or f(7)
w = f(0) and f(9)
v = f(2) and f(4)
cfg = {"retries": 0}
retries = cfg.get("retries") or 3
def greet(name=None):
    return (name or "friend").upper()
items = []
first = items and items[0]
def pick(a, b=None):
    return a or b or "none"
print(names, y, z, w, v)
print(calls, retries + 1, greet(), greet("ann"), first, pick(0), pick(0, 2), pick("a"))
ok = 1 > 0 or 2 > 3
x = 0
if x or items:
    print("wrong")
elif not (x and items):
    print("conditions stay boolean", ok)
"#,
        "['ann', 'unknown', 'unknown'] 5 3 0 4\n[0, 5, 3, 0, 2, 4] 4 FRIEND ANN [] none 2 a\nconditions stay boolean True\n",
    );
    // A typed condition with `or` keeps the function on the JIT.
    let r = ok("def small(n: int) -> bool:\n    return n < 10\n\ndef keep(n: int) -> bool:\n    return n % 5 == 0 or small(n)\n\ndef count(n: int) -> int:\n    c = 0\n    for i in range(n):\n        if i % 3 == 0 or keep(i):\n            c += 1\n    return c\n\nprint(count(1000))\n");
    assert_eq!(r.stdout, "472\n");
    assert!(r.native_calls >= 1, "{}", r.to_json());
}

#[test]
fn nested_defs_capture_outer_values() {
    out(
        r#"def process(items, factor):
    results = []
    seen = set()
    def scale(x):
        return x * factor
    def add(x):
        if x in seen:
            return False
        seen.add(x)
        results.append(scale(x))
        return True
    added = 0
    for i in items:
        if add(i):
            added += 1
    add(99)
    return results, added, sorted(items, key=scale)

def outer(n: int) -> int:
    def fib(k: int) -> int:
        if k < 2:
            return k
        return fib(k - 1) + fib(k - 2)
    total = 0
    for i in range(n):
        total += fib(i)
    return total

def word_counts(text):
    counts = {}
    def bump(w):
        counts[w] = counts.get(w, 0) + 1
    for w in text.split():
        bump(w)
    return counts

print(process([3, 1, 3, 2], 10))
print(outer(10), word_counts("a b a"))
"#,
        "([30, 10, 20, 990], 3, [1, 2, 3, 3])\n88 {'a': 2, 'b': 1}\n",
    );
}

#[test]
fn dict_and_set_comprehensions() {
    out(
        r#"prices = {"apple": 3, "pear": 5, "fig": 1}
cheap = {k: v * 2 for k, v in prices.items() if v < 4}
lengths = {len(k) for k in prices}
first = {k[0] for k in prices if k != "fig"}
squares = {n: n * n for n in range(4)}
print(cheap, sorted(lengths), sorted(first), squares)
"#,
        "{'apple': 6, 'fig': 2} [3, 4, 5] ['a', 'p'] {0: 0, 1: 1, 2: 4, 3: 9}\n",
    );
}

#[test]
fn collections_counter_and_defaultdict() {
    out(
        r#"from collections import Counter, defaultdict
import collections
words = "the cat and the hat and the bat".split()
c = Counter(words)
print(c["the"], c["dog"], c.get("cat"), c.most_common(2))
c["dog"] += 2
groups = defaultdict(list)
for w in words:
    groups[w[0]].append(w)
counts = collections.defaultdict(int)
for w in words:
    counts[w] += 1
nested = defaultdict(dict)
nested["a"]["b"] = 1
print(c["dog"], groups["t"], groups["q"], counts["and"], counts["zzz"], nested, Counter("abca").most_common(1))
"#,
        "3 0 1 [('the', 3), ('and', 2)]\n2 ['the', 'the', 'the'] [] 2 0 defaultdict(<class 'dict'>, {'a': {'b': 1}}) [('a', 2)]\n",
    );
}

#[test]
fn itertools_statistics_functools_string() {
    out(
        r#"import itertools, statistics, functools, string
from itertools import combinations, permutations
from functools import reduce
print(list(itertools.chain([1, 2], [3], (4, 5))), list(itertools.islice(range(10), 3)), list(itertools.islice(range(10), 2, 8, 2)))
print(list(itertools.product([1, 2], "ab")), list(combinations([1, 2, 3], 2)), list(permutations("abc", 2))[:3])
print(list(itertools.accumulate([1, 2, 3, 4])), [k for k, g in itertools.groupby("aabbbc")])
xs = [2, 4, 4, 4, 5, 5, 7, 9]
print(statistics.mean(xs), statistics.median(xs), statistics.pstdev(xs), round(statistics.stdev([1.0, 2.0, 3.0, 4.0]), 6))
print(statistics.variance(xs), statistics.pvariance(xs), statistics.mode(xs), statistics.mean([1, 2]), statistics.median([3, 1, 2]))
print(reduce(lambda a, b: a + b, [1, 2, 3, 4]), functools.reduce(lambda a, b: a * b, [1, 2, 3], 10))
print(string.ascii_lowercase, string.ascii_uppercase[:3], len(string.ascii_letters), string.digits, len(string.punctuation), repr(string.whitespace))
"#,
        "[1, 2, 3, 4, 5] [0, 1, 2] [2, 4, 6]\n[(1, 'a'), (1, 'b'), (2, 'a'), (2, 'b')] [(1, 2), (1, 3), (2, 3)] [('a', 'b'), ('a', 'c'), ('b', 'a')]\n[1, 3, 6, 10] ['a', 'b', 'c']\n5 4.5 2.0 1.290994\n4.571428571428571 4 4 1.5 2\n10 60\nabcdefghijklmnopqrstuvwxyz ABC 52 0123456789 32 ' \\t\\n\\r\\x0b\\x0c'\n",
    );
    // Combinatorial results count against the memory budget while they are built.
    let r = Sandbox::new(SandboxPolicy::strict_python().with_memory(Some(8 << 20))).eval("import itertools\nx = list(itertools.product(range(100), range(100), range(100), range(100)))\nprint(len(x))\n");
    assert!(matches!(code(&r), "R223" | "R224"), "{}", r.to_json());
    fault("import statistics\nprint(statistics.mean([]))\n", "R217");
}

#[test]
fn new_string_methods() {
    out(
        r#"print("a,b,c".rsplit(",", 1), "a b  c".rsplit(), "a b c".rsplit(None, 1))
print("123".isnumeric(), "12a".isnumeric(), "12a".isalnum(), " \t".isspace(), "hello world".title(), "hello".capitalize())
print("pre_x".removeprefix("pre_"), "x.py".removesuffix(".py"), "keep".removeprefix("zz"), "ab".center(6, "*"))
print("{} + {} = {}".format(1, 2, 3), "{0}{1}{0}".format("a", "b"), "{name}: {v:.2f}".format(name="pi", v=3.14159))
print("{:>5}|{!r}|{{x}}".format("ab", "q"))
"#,
        "['a,b', 'c'] ['a', 'b', 'c'] ['a b', 'c']\nTrue False True True Hello World Hello\nx x keep **ab**\n1 + 2 = 3 aba pi: 3.14\n   ab|'q'|{x}\n",
    );
}

#[test]
fn numpy_float_ranges_broadcasting_and_reductions() {
    out(
        r#"import numpy as np
x = np.array([-1.0, 2.0, -3.0, 4.0])
print(np.arange(0.0, 1.0, 0.25), np.arange(5.0), np.arange(3))
print(np.arange(0.0, 1.0, 0.25) + np.ones(4), np.linspace(0, 1, 5))
print(np.maximum(x, 0.0), np.minimum(x, 1.0), np.maximum(0.0, x))
print(np.clip(x, -1.5, 1.5), np.std(x), np.var(x), np.argmax(x), np.argmin(x))
print(np.eye(2), np.where(x > 0, x, 0.0), np.where(x > 0, 1.0, -1.0))
a = np.array([1.0, 2.0, 3.0])
b = np.array([4.0, 5.0, 6.0])
m = np.array([[1.0, 2.0], [3.0, 4.0]])
print(float(np.dot(a, b)), np.dot(m, m), np.dot(m, np.array([1.0, 1.0])))
def relu(v):
    return np.maximum(v, 0.0)
print(relu(x).sum(), int(np.argmax(relu(x))))
"#,
        "[0.   0.25 0.5  0.75] [0. 1. 2. 3. 4.] [0 1 2]\n[1.   1.25 1.5  1.75] [0.   0.25 0.5  0.75 1.  ]\n[0. 2. 0. 4.] [-1.  1. -3.  1.] [0. 2. 0. 4.]\n[-1.   1.5 -1.5  1.5] 2.692582403567252 7.25 3 2\n[[1. 0.]\n [0. 1.]] [0. 2. 0. 4.] [-1.  1. -1.  1.]\n32.0 [[ 7. 10.]\n [15. 22.]] [3. 7.]\n6.0 3\n",
    );
}

#[test]
fn compiled_python_runs_the_new_features() {
    let src = r#"import json, csv, statistics
from collections import Counter
import numpy as np

def summarize(rows):
    totals = {}
    def add(region, amount):
        totals[region] = totals.get(region, 0.0) + amount
    for row in rows:
        add(row.get("region") or "unknown", float(row["qty"]))
    return totals

with open("data/sales.csv") as f:
    rows = list(csv.DictReader(f))
rows.append({"region": "", "qty": "2"})
totals = summarize(rows)
with open("out/summary.json", "w") as f:
    json.dump(totals, f)
regions = Counter(r["region"] or "unknown" for r in rows)
qty = np.array([float(r["qty"]) for r in rows])
print(read_file("out/summary.json"), regions.most_common(1), statistics.mean([3, 5, 2]), float(np.maximum(qty, 4.0).sum()))
"#;
    let mut sb = files_sandbox();
    let want = sb.eval(src);
    assert!(want.ok, "{}\n{}", want.to_json(), lowered(src));
    assert_eq!(want.stdout, "{\"north\": 3.0, \"south\": 5.0, \"unknown\": 2.0} [('north', 1)] 3.3333333333333335 13.0\n");
    let p = sb.compile(src).unwrap();
    for _ in 0..2 {
        assert_eq!(comparable(&sb.eval_compiled(&p)), comparable(&want));
    }
    // A compiled `with open` still meets the capability gate on every run.
    let p = sb.compile("with open(\"/etc/passwd\") as f:\n    print(f.read())\n").unwrap();
    assert_eq!(code(&sb.eval_compiled(&p)), "R222");
    let p = sb.compile("with open(\"notes.txt\", \"w\") as f:\n    f.write(\"x\")\n").unwrap();
    assert_eq!(code(&sb.eval_compiled(&p)), "R222");
}

// ---------------------------------------------------------------------------------------------
// classes with __init__ and methods

const COUNTER: &str = r#"
class Counter:
    """Counts things."""
    def __init__(self, start: int = 0):
        self.count = start
    def inc(self, n: int = 1) -> int:
        self.count += n
        return self.count
    def value(self) -> int:
        return self.count
    def reset(self):
        self.count = 0
    @staticmethod
    def starting_at(n: int) -> "Counter":
        return Counter(n)
"#;

#[test]
fn classes_with_init_default_args_and_methods() {
    out(
        &format!(
            "{COUNTER}
a = Counter()
a.inc()
x = a.inc(5)
print(a.value(), x, a.count)
c = Counter.starting_at(10)
c.reset()
c.inc(n=2)
print(c.value(), [Counter(i).value() for i in range(3)])
if a.inc() > 6:
    print(\"big\", a.count)
total = 0
for k in range(3):
    total += a.inc(k)
print(total, a.count)
"
        ),
        "6 6 6\n2 [0, 1, 2]\nbig 7\n25 10\n",
    );
}

#[test]
fn class_instances_are_shared_references() {
    // `b = a` names the same object, as in Python.
    out(
        &format!(
            "{COUNTER}
a = Counter(1)
b = a
b.inc(100)
xs = [Counter(), Counter(5)]
xs[1].inc()
ys = xs
ys[0].inc(7)
print(a.value(), b.value(), xs[0].value(), xs[1].value(), ys[0].value())
def bump(c: Counter) -> int:
    c.inc(1000)
    return c.value()
print(bump(a), a.value())
"
        ),
        "101 101 7 6 7\n1101 1101\n",
    );
}

#[test]
fn classes_hold_lists_nested_objects_and_class_attributes() {
    out(
        r#"from dataclasses import dataclass
from typing import List

class Stats:
    def __init__(self):
        self.n = 0
        self.total = 0
        self.items = []
    def add(self, x: float):
        self.n += 1
        self.total += x
        self.items.append(x)
    def mean(self) -> float:
        return self.total / self.n if self.n else 0.0

class Inventory:
    LIMIT = 3
    def __init__(self, name: str):
        self.name = name
        self.stats = Stats()
        self.tags: List[str] = []
    def record(self, x: float) -> bool:
        if len(self.tags) >= Inventory.LIMIT:
            return False
        self.stats.add(x)
        self.tags.append(f"t{x}")
        return True

@dataclass
class Point:
    x: float
    y: float
    def norm2(self) -> float:
        return self.x * self.x + self.y * self.y
    def scale(self, k: float):
        self.x *= k
        self.y *= k

inv = Inventory("spuds")
for v in [1.5, 2.5, 3.0, 4.0]:
    print(inv.record(v), end=" ")
print()
print(inv.name, inv.stats.n, round(inv.stats.mean(), 4), inv.tags, inv.stats.items)
p = Point(3.0, 4.0)
p.scale(2)
print(p.norm2(), p)
pts = [Point(1.0, 1.0), Point(2.0, 0.0)]
pts[0].scale(3)
print(pts[0].x, sum(q.norm2() for q in pts))
"#,
        "True True True False \nspuds 3 2.3333 ['t1.5', 't2.5', 't3.0'] [1.5, 2.5, 3.0]\n100.0 Point(x=6.0, y=8.0)\n3.0 22.0\n",
    );
}

#[test]
fn methods_that_change_self_call_each_other() {
    out(
        r#"class Account:
    fee: float = 0.5
    def __init__(self, owner: str, balance: float = 0.0):
        self.owner = owner
        self.balance = balance
        self.log = []
    def deposit(self, amount: float):
        self.balance += amount
        self.log.append(("in", amount))
    def withdraw(self, amount: float) -> bool:
        if amount + self.fee > self.balance:
            return False
        self.balance -= amount + self.fee
        self.log.append(("out", amount))
        return True
    def transfer_in(self, amounts):
        for a in amounts:
            self.deposit(a)
        return len(self.log)

acct = Account("spud")
n = acct.transfer_in([10.0, 5.0])
ok = acct.withdraw(4.0)
bad = acct.withdraw(100.0)
print(n, ok, bad, acct.balance, acct.log)
"#,
        "2 True False 10.5 [('in', 10.0), ('in', 5.0), ('out', 4.0)]\n",
    );
}

#[test]
fn classes_have_the_whole_object_model() {
    for (src, stdout) in [
        ("class A:\n    def hi(self): return 'A'\nclass B(A):\n    def hi(self): return super().hi() + 'B'\nprint(B().hi(), isinstance(B(), A))\n", "AB True\n"),
        ("class M(type):\n    def __call__(cls, *a): return ('made', a)\nclass C(metaclass=M):\n    x = 1\nprint(C(1), C.x)\n", "('made', (1,)) 1\n"),
        ("class P:\n    def __init__(self):\n        self.v = 1\n    @property\n    def double(self):\n        return self.v * 2\n    @double.setter\n    def double(self, n): self.v = n // 2\np = P()\np.double = 10\nprint(p.double, p.v)\n", "10 5\n"),
        ("class G:\n    def __getattr__(self, n):\n        return n.upper()\nprint(G().abc)\n", "ABC\n"),
        ("class R:\n    def __repr__(self):\n        return \"r\"\n    def __add__(self, o): return 'sum'\nprint(R(), [R()], R() + 1)\n", "r [r] sum\n"),
        ("class S:\n    n = 0\n    @classmethod\n    def make(cls):\n        cls.n += 1\n        return cls()\nS.make(); S.make()\nprint(S.n)\n", "2\n"),
        (&format!("{COUNTER}\nc = Counter()\nxs = [c.inc() for _ in range(3)]\nprint(xs)\n"), "[1, 2, 3]\n"),
    ] {
        out(src, stdout);
    }
}

#[test]
fn class_lowering_is_a_record_and_functions() {
    let text = lowered(&format!("{COUNTER}\nc = Counter(2)\nc.inc()\nv = c.value()\n"));
    let squeezed: String = text.chars().filter(|c| *c != ' ').collect();
    for want in ["type Counter(count: int = 0)", "fn __init_Counter(start: int = 0) -> Counter", "fn Counter__inc(var self: Counter, n: int = 1) -> tuple[Counter, int]", "fn Counter__value(self: Counter) -> int", "fn Counter__reset(var self: Counter) -> Counter", "fn Counter__starting_at(n: int) -> Counter", "c = Counter__inc(c)[0]", "Counter__value(c)"] {
        let w: String = want.chars().filter(|c| *c != ' ').collect();
        assert!(squeezed.contains(&w), "missing `{want}` in:\n{text}");
    }
}

// ---------------------------------------------------------------------------------------------
// heapq, bisect, operator, datetime

#[test]
fn heapq_updates_lists_in_place() {
    out(
        r#"import heapq
from heapq import heappush, heappop
h = [5, 1, 8, 3, 9, 2]
heapq.heapify(h)
print(h)
heapq.heappush(h, 0)
heappush(h, 7)
smallest = heapq.heappop(h)
nxt = heappop(h)
print(smallest, nxt, h)
print(heapq.heappushpop(h, 4), heapq.heapreplace(h, 10), h)
print(heapq.nlargest(3, [4, 1, 7, 3, 9]), heapq.nsmallest(2, [4, 1, 7, 3, 9]), heapq.nlargest(2, ["bb", "a", "ccc"], key=len))
def topk(xs, k):
    hp = []
    for x in xs:
        heapq.heappush(hp, x)
        if len(hp) > k:
            heapq.heappop(hp)
    return sorted(hp)
print(topk([5, 2, 9, 1, 7, 3], 3))
class Queue:
    def __init__(self):
        self.h = []
    def push(self, pri: int, item: str):
        heapq.heappush(self.h, (pri, item))
    def pop(self) -> str:
        return heapq.heappop(self.h)[1]
q = Queue()
q.push(3, "c")
q.push(1, "a")
q.push(2, "b")
print(q.pop(), q.pop(), len(q.h))
"#,
        "[1, 3, 2, 5, 9, 8]\n0 1 [2, 3, 7, 5, 9, 8]\n2 3 [4, 5, 7, 10, 9, 8]\n[9, 7, 4] [1, 3] ['ccc', 'bb']\n[5, 7, 9]\na b 1\n",
    );
    // Popping an empty heap is IndexError (R205), which `except IndexError` catches.
    out("import heapq\nh = []\ntry:\n    heapq.heappop(h)\nexcept IndexError:\n    print('empty')\n", "empty\n");
}

#[test]
fn bisect_and_insort() {
    out(
        r#"import bisect
a = [1, 3, 3, 7]
print(bisect.bisect_left(a, 3), bisect.bisect_right(a, 3), bisect.bisect(a, 4), bisect.bisect_left(a, 0), bisect.bisect_right(a, 99))
bisect.insort(a, 5)
bisect.insort_left(a, 3)
bisect.insort_right(a, 0)
print(a)
grades = "FDCBA"
print([grades[bisect.bisect([60, 70, 80, 90], s)] for s in [33, 99, 77, 70, 89, 90, 100]])
"#,
        "1 3 3 0 4\n[0, 1, 3, 3, 3, 5, 7]\n['F', 'A', 'C', 'C', 'B', 'A', 'A']\n",
    );
}

#[test]
fn operator_itemgetter_and_arithmetic() {
    out(
        r#"import operator, functools
from operator import itemgetter
rows = [{"name": "a", "score": 3}, {"name": "b", "score": 9}, {"name": "c", "score": 5}]
print([r["name"] for r in sorted(rows, key=operator.itemgetter("score"))])
pairs = [(1, "z"), (0, "y"), (2, "x")]
print(sorted(pairs, key=itemgetter(1)), max(pairs, key=itemgetter(0)), sorted(pairs, key=itemgetter(1, 0))[0])
print(operator.add(2, 3), operator.mul(4, 2.5), operator.sub(9, 4), operator.truediv(7, 2), operator.floordiv(7, 2), operator.mod(7, 3), operator.neg(5))
print(operator.add("po", "tato"), operator.mul("ab", 3))
print(functools.reduce(operator.add, [1, 2, 3, 4]), functools.reduce(operator.mul, [1, 2, 3, 4], 10))
"#,
        "['a', 'c', 'b']\n[(2, 'x'), (0, 'y'), (1, 'z')] (2, 'x') (2, 'x')\n5 10.0 5 3.5 3 1 -5\npotato ababab\n10 240\n",
    );
}

#[test]
fn datetime_dates_and_timedeltas() {
    out(
        r#"import datetime
from datetime import date, timedelta

d = datetime.date(2024, 1, 15)
e = date.fromisoformat("2024-03-01")
print(d, e.isoformat(), d.year, d.month, d.day, d.weekday(), d.isoweekday(), d.strftime("%d %b %Y"))
week = timedelta(days=7)
n = d + week
p = d - timedelta(days=3)
gap = e - d
print(n, p, gap.days, gap.total_seconds(), d < e, d == date(2024, 1, 15), max([e, d]), sorted([e, d, n])[0])
t2 = timedelta(hours=36) + timedelta(minutes=30)
print(t2.days, t2.seconds, (week * 2).days, week < t2, timedelta(weeks=1) == week, (-week).days, (t2 - week).days)
deadline = d + timedelta(weeks=2, days=1)
print(f"due {deadline} ({(deadline - d).days} days, {deadline.year})")
print(date(2024, 2, 28) + timedelta(days=1), date(2023, 12, 31) + timedelta(days=1), (date(2025, 1, 1) - date(2024, 1, 1)).days)
"#,
        "2024-01-15 2024-03-01 2024 1 15 0 1 15 Jan 2024\n\
         2024-01-22 2024-01-12 46 3974400.0 True True 2024-03-01 2024-01-15\n\
         1 45000 14 False True -7 -6\n\
         due 2024-01-30 (15 days, 2024)\n\
         2024-02-29 2024-01-01 366\n",
    );
    // An impossible date is ValueError (R217).
    let r = fault("from datetime import date\nd = date(2024, 2, 30)\n", "R217");
    assert_eq!(r.error.as_ref().unwrap().line, 2);
}

// ---------------------------------------------------------------------------------------------
// Phase-2 frontend-turbo: Python idioms, strict str+int, diagnostics & eval cache

#[test]
fn python_str_plus_int_is_a_type_error() {
    let r = fault("x = 'a' + 1\n", "R206");
    assert_eq!(r.error.as_ref().unwrap().message, "TypeError: can only concatenate str (not \"int\") to str", "{}", r.to_json());
    for (src, op) in [("x = 1 + 'a'\n", "+: 'int' and 'str'"), ("1 | 'x'", "|: 'int' and 'str'")] {
        let r = fault(src, "R206");
        assert_eq!(r.error.as_ref().unwrap().message, format!("TypeError: unsupported operand type(s) for {op}"), "{}", r.to_json());
    }
    out("try:\n    'a' + 1\nexcept TypeError as e:\n    print(e)\n", "can only concatenate str (not \"int\") to str\n");
}

#[test]
fn star_unpacking_idioms() {
    out(
        r#"xs = [1, 2, 3, 4]
a, *b, c = xs
print(a, b, c)
first, *rest = [10, 20, 30]
*init, last = [10, 20, 30]
p, *mid, q = [7, 8]
print(first, rest, init, last, p, mid, q)
# Rebinding existing variables via star unpacking
a, *b, c = [9, 8, 7, 6, 5]
print(a, b, c)
"#,
        "1 [2, 3] 4\n10 [20, 30] [10, 20] 30 7 [] 8\n9 [8, 7, 6] 5\n",
    );
}

#[test]
fn walrus_operator_idioms() {
    out(
        r#"xs = [1, 2, 3, 4]
if (n := len(xs)) > 2:
    print("len", n)

v = 5
if (a := v - 10) > 0:
    print("pos", a)
elif (b := v + 1) == 6:
    print("elif", b)

i = 4
acc = []
while (i := i - 1) > 0:
    acc.append(i)
print(acc)

y = (x := 3) + x * 2
print(x, y)

doubled = [t * 2 for k in range(5) if (t := k * 3) > 5]
print(doubled)
"#,
        "len 4\nelif 6\n[3, 2, 1]\n3 9\n[12, 18, 24]\n",
    );
}

#[test]
fn dict_merge_and_percent_formatting() {
    out(
        r#"a = {"x": 1, "y": 2}
b = {"y": 20, "z": 3}
c = a | b
print(c["x"], c["y"], c["z"], a["y"])
a |= {"w": 4, "x": 10}
print(a["x"], a["w"])
# Int and set | still work normally
print(3 | 4, sorted({1, 2} | {2, 3}))
# Percent string formatting
print("%d items" % 3)
print("%s=%04d (%.2f)" % ("k", 7, 3.14159))
print("100%% %s" % "ok")
pair = ("hi", 42)
print("%s:%d" % pair)
"#,
        "1 20 3 2\n10 4\n7 [1, 2, 3]\n3 items\nk=0007 (3.14)\n100% ok\nhi:42\n",
    );
}

#[test]
fn for_and_while_else_idioms() {
    out(
        r#"found = -1
for i in range(5):
    if i == 3:
        found = i
        break
else:
    found = 99
print(found)

for i in range(3):
    if i == 99:
        break
else:
    print("completed")

n = 0
while n < 3:
    n += 1
else:
    print("while_done", n)

m = 0
while m < 5:
    if m == 2:
        break
    m += 1
else:
    print("should_not_print")
print("m", m)

# Nested loop break does not cancel outer else
for i in range(2):
    for j in range(3):
        if j == 1:
            break
else:
    print("outer_else")
"#,
        "3\ncompleted\nwhile_done 3\nm 2\nouter_else\n",
    );
}

#[test]
fn isinstance_tuple_filter_truthy_and_none_default() {
    out(
        r#"def kind(x):
    return isinstance(x, (int, float))
print(kind(3), kind(2.5), kind("hi"))

res = list(map(lambda x: x * 2, filter(lambda x: x % 2, range(6))))
print(res)

def make_list(x=None):
    if x is None:
        x = []
    x.append(1)
    return x
print(make_list(), make_list([9]))
"#,
        "True True False\n[2, 6, 10]\n[1] [9, 1]\n",
    );
}

#[test]
fn diagnostics_did_you_mean_and_arity_details() {
    let r = fault("s = 'abc'\ns.uper()\n", "R206");
    assert_eq!(r.error.as_ref().unwrap().hint.as_deref(), Some("did you mean `upper`?"), "{}", r.to_json());

    let r2 = fault("nums = [1, 2]\nnums.apend(3)\n", "R206");
    assert_eq!(r2.error.as_ref().unwrap().hint.as_deref(), Some("did you mean `append`?"), "{}", r2.to_json());

    let r3 = fault("import jsn\n", "R200");
    assert!(r3.error.as_ref().unwrap().hint.as_deref().unwrap_or("").contains("did you mean `json`?"), "{}", r3.to_json());

    let diags = check_source_with_dialect("def add(a, b):\n    return a + b\nadd(1)\n", "t.py", Dialect::Python);
    let e = diags.iter().find(|d| d.code == "E106").expect("E106");
    assert!(e.msg.contains("`add`"), "{:?}", e);
    assert!(e.related.iter().any(|r| r.msg.contains("add(a, b)")), "{:?}", e);

    let yukon = potatolang::py_dialect::lower_to_yukon("x = 1 + 2\n", "t.py").unwrap();
    assert!(yukon.contains("var x = 1 + 2"), "{yukon}");
}

#[test]
fn eval_cache_respects_inputs_vfs_and_policy() {
    let mut sb = Sandbox::strict_python();
    let r1 = sb.eval("1 + 2 * 3");
    let r2 = sb.eval("1 + 2 * 3");
    assert_eq!(comparable(&r1), comparable(&r2));
    assert_eq!(r2.result_json, "7");

    // Changing inputs must not hit a stale cache entry.
    let mut sb_in = Sandbox::strict_python().with_input("n", Value::Int(10));
    assert_eq!(sb_in.eval("n * 2").result_json, "20");
    sb_in.set_input("n", Value::Int(25));
    assert_eq!(sb_in.eval("n * 2").result_json, "50");

    // Changing an imported virtual Yukon module must invalidate the eval cache.
    let mut sb_mod = Sandbox::strict().with_virtual_text("m.ptl", "fn val() -> int\n    return 1\nend\n");
    assert_eq!(sb_mod.eval("import m\nm.val()\n").result_json, "1");
    sb_mod.virtual_fs_mut().write("m.ptl", b"fn val() -> int\n    return 2\nend\n").unwrap();
    assert_eq!(sb_mod.eval("import m\nm.val()\n").result_json, "2");

    // Tightening fuel policy on identical source must still enforce the new budget.
    let spin = "n = 0\nfor i in range(10000):\n    n += i\nn\n";
    assert!(sb.eval(spin).ok);
    let mut tight = Sandbox::new(SandboxPolicy::strict_python().with_fuel(Some(50)));
    assert_eq!(code(&tight.eval(spin)), "R223");
}

#[test]
fn jit_fstring_constants_and_locals_never_mutate_in_place() {
    let src = r#"def bench(n: int) -> str:
    prefix = "tag_"
    parts = [f"item_{i}" for i in range(n)]
    tagged = [f"{prefix}{i}" for i in range(n)]
    return f"{len(','.join(parts))}:{parts[0]}:{parts[-1]}:{prefix}:{tagged[0]}:{tagged[-1]}"

out = [bench(200) for _ in range(5)]
print("|".join(out))
"#;
    let r = Sandbox::strict_python().eval(src);
    assert!(r.ok, "{}", r.to_json());
    assert!(r.native_calls >= 1, "must execute via JIT: {}", r.to_json());
    let single = "1689:item_0:item_199:tag_:tag_0:tag_199";
    let expected = format!("{single}|{single}|{single}|{single}|{single}\n");
    assert_eq!(r.stdout, expected);
}
