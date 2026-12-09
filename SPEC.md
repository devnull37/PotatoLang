# PotatoLang (ptl) Yukon

> PotatoLang (ptl) Yukon: write Python 3, close every block with `end`, declare names with `let`/`var`; no classes, no try, no imports.

Every accepted Python spelling means what it means in Python 3; other spellings are `potato check` errors with a fix. One statement per line. A block body is indented 4 spaces (no tabs)
and its `end` lines up with the header. Brackets may span lines; no `\` continuation.
A name ends with its block (`if`, `for`, `while`, `fn`): sibling blocks may reuse it; a block cannot repeat or hide a name (E108).

## A whole program

```ptl
# stdin: "name score" lines. Prints who passed, sorted by name.
type Result(name: str, score: int)

fn parse(line: str) -> Result
    let name, score = line.split()
    return Result(name, int(score))
end

let results = [parse(line) for line in read_lines() if line.strip() != ""]
let passed = sorted([r.name for r in results if r.score >= 50])
print(f"{len(passed)} of {len(results)} passed")
for name in passed
    print(f"- {name}")
end
```

## Constructs

```ptl
let limit = 10            # let: never changes (also no limit.append, no p.x = ...)
var total = 0             # var: can change
total += limit
let a, b = 1, 2
print(total, a, b)        # 10 1 2
```

```ptl
print(7 / 2, 7 // 2, -7 % 3, 2 ** 10, -2 ** 2)   # 3.5 3 2 1024 -4
print(round(2.5), round(3.14159, 2), int(-3.9))  # 2 3.14 -3
print(0.1 + 0.2, 1e-5, 6 ^ 3, 1 < 2 < 3)         # 0.30000000000000004 1e-05 5 True
```

```ptl
let s = "Spud likes soil"
print(s.upper(), s.split(), s[:4], s[-4:], len(s), "soil" in s)
print(f"{3.14159:.2f}|{42:>5}|{s!r}|{s[::-1]}")
```

```ptl
for i in range(4)
    if i == 0
        print("zero")
    elif i % 2 == 1
        print("odd", i)
    else
        print("even", i)
    end
end
```

```ptl
var n = 27
var steps = 0
while n != 1
    n = n // 2 if n % 2 == 0 else 3 * n + 1
    steps += 1
end
print(steps)              # 111
```

```ptl
var xs = [3, 1, 2]
xs.append(5)
xs.sort(reverse=True)
print(xs, xs[-1], xs[1:3], sum(xs), [x * x for x in xs if x > 1])
for i, x in enumerate(xs)
    print(i, x)
end
```

```ptl
var stock = {"apple": 3}
stock["pear"] = 0
stock["apple"] += 2
for k, v in stock.items()
    print(k, v)
end
print(stock.get("kiwi", 0), "pear" in stock, {1, 2} | {3}, (1, "a"))
```

```ptl
fn area(w: float, h: float = 1.0) -> float
    return w * h
end

print(area(2.0), area(2.0, h=3.0), sorted(["bb", "a", "ccc"], key=lambda t: len(t)))
```

```ptl
type Point(x: float, y: float)

var p = Point(1.0, 2.0)
p.x = 5.0
print(p, p == Point(5.0, 2.0))    # Point(x=5.0, y=2.0) True
```

```ptl
var a = [1, 2]
var b = a                 # a copy: values, not references
b.append(3)
print(a, b)               # [1, 2] [1, 2, 3]
```

```ptl
fn half(s: str) -> int
    let n = parse_int(s)  # int | None: check for None before use
    if n is None
        return -1
    end
    return n // 2
end

print(half("42"), half("x"))     # 21 -1
```

```ptl test
fn double(x: int) -> int
    return x * 2
end

test "double"
    assert double(4) == 8, "4 doubles to 8"
    assert fails(double(2 ** 62), "R202")
end
```

## Not Python

| Python habit | In ptl, write |
|---|---|
| indentation ends a block; `if c: x` | `end` closes every block; indent must match it (E122); no one-line blocks |
| `x = 1` makes a name | `let x = 1` (fixed) or `var x = 1` (E109) |
| `b = a` shares a list | assignment, arguments and returns copy; return the changed value |
| change a parameter or a `let` | `var ys = xs`, or `fn f(var xs)` (E107) |
| `if xs:`, `while n:` | `if len(xs) > 0`, `while n != 0` (T308) |
| `try`/`except`, `raise E("m")` | check first (`parse_int`, `d.get`, `s.find`); `fail("m")` aborts |
| use an `Optional` value directly | narrow `T \| None` with `if x is None` first (T301) |
| big ints, `nan` | `int` is 64-bit; overflow, NaN and new inf abort (R202, X406); `inf` is a constant |
| `class`, `with`, `yield`, `async`, nested `def` | `type P(x: int)` records, top-level `fn`, `lambda` |
| shared `def f(xs=[])`; closures see later changes | defaults are new on each call; `lambda` keeps values from when it was made |
| `a is b` | `a == b`; `is` only in `is None` / `is not None` |
| `import math`, `np.zeros` | `math.sqrt`, `random.randint`, `zeros` are built in; `import util` loads `util.ptl` |
| `"n=" + 5` is a TypeError | `+` with a `str` converts: `"n=5"` |
| `sorted(xs)` alone | `xs.sort()` or `xs = sorted(xs)` (E124) |
| NumPy broadcast `(N) + (N, 1)` | equal ranks, a scalar, or bias `(B, K) + (K)`; else X402, write `y[:, None]` |
| `loss.backward()`, `no_grad` | `grad(f)(p, x)`, `value_and_grad(f)(p, x)` |

## Builtins (no imports)

- Output/input: `print(*xs, sep=" ", end="\n") input(prompt) read_all() read_lines() read_file(path) write_file(path, s) exit(code)`
- Numbers: `abs round divmod pow min max sum int float bool parse_int parse_float`; `math.sqrt exp log sin cos atan2 floor ceil gcd isclose pi inf`
- Text: `len str repr ord chr`; `s.upper lower strip split splitlines join replace startswith endswith find index count isdigit isalpha zfill ljust rjust partition`
- Lists: `len range enumerate zip sorted reversed list any all map filter`; `xs.append extend insert pop remove index count sort reverse copy`
- Dicts, sets, tuples: `dict set tuple`; `d.get keys values items pop setdefault update`; `s.add remove discard union intersection difference`
- Modules: `random.seed random randint uniform gauss choice shuffle sample` (seed 0 by default) · `time.time perf_counter sleep` · `json.loads dumps load dump`
- Batteries (`--section builtins`): `csv` `os` `path` `glob` `sys.argv` `re` (`str | None`) `datetime` (ISO `str`) `requests` `subprocess` (dicts) `plot`
- Checks: `isinstance(x, int) assert c, "msg" assert_close(a, b) fails(expr, "R214") fail(msg)`
- Tensors: `tensor zeros ones randn arange @ sum mean softmax cross_entropy grad adam` (`potato spec --section ml`)

## Python interop and threads (VM tier; JIT and native code run these on the VM)

`import py "numpy" as np` is `let np = py_import("numpy")`; `py_eval("lambda x: x + 1")` makes a Python value.
Calls, attributes, `x[i]`, `len` and `for` on Python values follow Python.
Plain values, numpy arrays and tensors cross by value; other objects stay opaque handles. No callbacks into ptl. Errors P900-P903.

Threads: `let h = spawn f(a)`, `h.join()`; `let tx, rx = chan()`, `tx.send(v)`, `rx.recv()`; `par_map(f, xs)`, `par_for i in xs`. Values move or copy, never share.

## Tools and the fix loop

After every edit: run `potato check f.ptl --json`, apply `machine` fixes with `potato fix f.ptl`,
then `potato test f.ptl --json`, then `potato run f.ptl`. One problem per line:

```text
main.ptl:12:5-10 E107 `total` is a let, it cannot change; fix(machine) 11:5-8 => var
```

`potato explain E107` explains a code. More: `potato spec --section builtins|ml|errors|tools`.
Packages (`potato add`) and editions: `--section tools`.
Exit codes: 0 ok, 1 error/fault/failed test, 2 usage, 3 edit rejected, 4 limit, `exit(n)` gives n.

## Remember

1. `let x = 1` / `var x = 1`, never bare `x = 1`; `end` closes every block at the header's indent.
2. Values copy; `b = a` never aliases.
3. Conditions are `bool`, not `if xs`.
4. No `try`/`raise`: check first, `fail("m")` to stop, `if x is None` before using `T | None`.
