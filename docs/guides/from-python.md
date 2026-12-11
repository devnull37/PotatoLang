# Moving from Python to ptl

ptl keeps Python expression and library spellings where they keep Python meaning. The biggest changes
are declarations, block endings, value semantics, type narrowing, and the lack of exceptions and
truthiness. For the full rule list, see the [Yukon spec](../../SPEC.md#not-python).

## Differences to account for

| Python | ptl |
|---|---|
| Indentation ends a block; one-line suites are allowed. | Every block ends with `end`, aligned with its header; use four spaces and one statement per line. |
| `x = 1` creates or updates a name. | Declare once with `let x = 1` or `var x = 1`. `let` cannot be rebound or mutated. |
| `b = a` shares mutable objects. | Assignment, arguments, and returns copy values; shared storage uses copy-on-write. Mutate a local `var` and return it when the caller needs the result. |
| A function can rebind or mutate its parameters. | Parameters are immutable. Use `fn f(var xs: list[int])` for a mutable local copy. |
| Empty collections and other values can be conditions. | Conditions must be `bool`. Write `if len(xs) > 0`, or test a specific value. |
| `try`/`except`, `raise`, and exception recovery. | There is no exception handling. Check expected absence first; use `fail(msg)` only for an abort. |
| Optional values can flow until a runtime check. | Narrow `T | None` with `if x is None` / `is not None` before using it as `T`. |
| Integers grow as needed; NaN is a float value. | `int` is signed 64-bit; overflow faults. NaN and new infinity from finite operands fault. |
| Classes, nested definitions, generators, async functions. | Use top-level `type` records, top-level `fn`, and `lambda`. Classes and those control forms are unsupported. (The Python 3 dialect of `potato sandbox` accepts nested `def` and classes with `__init__` and methods.) |
| Identity tests compare object identity. | `is` is only for `None` checks; use `==` for value equality. |
| `import math`, then call `math.sqrt`. | `math.sqrt` and `random`/`json`/`time` names are built in; a sibling ptl module uses `import util`. |
| `sorted(xs)` may be called for side effects and ignored. | Keep the result: `let ys = sorted(xs)`, or mutate a `var` with `xs.sort()`. |
| NumPy uses trailing-dimension broadcasting. | Tensor broadcasting is stricter: equal ranks, a scalar, or a last-axis bias. Use `x[:, None]` where needed. |

`potato migrate old.ptl -o new.ptl` rewrites supported 1.x and 2.0-alpha spellings. Then review the
result for semantic changes, especially aliasing, parameter mutation, exceptions, truthiness, integer
range, and unsupported Python syntax. Run `potato check file.ptl --json`, apply safe fixes with
`potato fix file.ptl`, then run tests.

## Standard-library-shaped batteries

| Python task | ptl surface and difference |
|---|---|
| JSON | `json.loads` / `dumps` for text; `json.load(path)` / `dump(value, path)` for files. |
| CSV | `csv.loads` / `dumps`, `read` / `write`, and `read_dicts` / `write_dicts`; rows are materialized values. |
| Files and paths | `read_file` / `write_file` plus `os.listdir`, `os.path.*`, and `glob.glob`. |
| Regular expressions | `re.search`, `match`, `fullmatch`, captures, `sub`, and `split`. Patterns use Rust regex syntax; lookaround and pattern backreferences are not supported. |
| HTTP | `requests.get/post/put/patch/delete/head` return a dict with status, text, headers, and URL; a non-2xx response does not raise, while a network failure faults. |
| Child process | `subprocess.run` returns a dict with return code and captured text; a nonzero exit does not raise. |
| Date/time | `datetime` accepts and returns ISO strings rather than Python datetime objects. Its functions cover parsing, formatting, timestamps, weekdays, and arithmetic. |
| NumPy / Python libraries | Use `import py "numpy" as np` or `py_import`; see [Python interop](#python-interop). |

See [built-in signatures](../../spec/builtins.md) for the supported surface and return types.

## Example: values and optional results

```ptl
fn half(text: str) -> int
    let value = parse_int(text)
    if value is None
        return -1
    end
    return value // 2
end

var original = [1, 2]
var edited = original
edited.append(3)
print(original, edited, half("9"), half("x"))
```

## Python interop

```ptl
import py "json" as pyjson

let record = pyjson.loads("{\"name\":\"Ada\",\"active\":true}")
print(record["name"], record["active"])
```

The [Python interop contract](../../SPEC.md) says the module loads on first use. Set `PTL_PYTHON_LIB` or `VIRTUAL_ENV` when libpython or the
needed package is outside the default search path. Scalars, strings, lists, tuples, dicts, sets, and
NumPy arrays cross by value (NumPy arrays become ptl tensors); other Python objects remain opaque
handles. Python callbacks into ptl are not available. Interop executes on the VM, including when
called from JIT or native code, so it is a boundary for gradual migration rather than a native ABI.
The separate [C ABI](../DESIGN-YUKON.md) is limited to Linux x86-64 SysV and does not
add Python callbacks. Interop errors use [P900–P903](../../spec/errors.md).
