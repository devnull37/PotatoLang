# Sandbox and Code Mode

PotatoLang ships a deny-by-default sandbox written in Rust. It runs Python 3 (and
classic PotatoLang `.ptl`) in-process, with no CPython, no containers and no `pip install`. Use it
to run code that an AI agent wrote, to give an agent "Code Mode" (write one short program instead
of calling twenty tools), for fast data and tensor scripts, and for evaluation harnesses that need
reproducible, metered runs.

## Why use it

- **Fast to start.** A strict in-process `Sandbox::eval` of a small expression takes a median of
  3.2 us with parse and compile (0.66 us with `eval_compiled`, 0.48 us with
  `SandboxRunner::run_value`), and a fresh `potato sandbox` process takes 4.88 ms, against 17.52 ms
  for a fresh `python3`. From Python, `eval_compiled` takes 5.1 us per call and
  `eval_compiled_value` 2.8 us ([measurements](../../bench/sandbox/measurements.txt)).
- **Stateful and transactional.** A workspace (or a Code Mode session) keeps variables,
  functions, classes, imports and virtual files across turns, and a failed turn changes nothing.
  Copy-on-write snapshots and forks of a workspace that holds a 100,000-element list, a
  10,000-entry dict and a 256x256 tensor take 0.04 us each in Rust and about 2 us from Python
  ([measurements](../../bench/sandbox/measurements.txt)).
- **Real Python.** Classes, generators, `async`, `match`, exceptions, big integers and shared
  objects work as in CPython 3.13. Programs that an analysis proves equal run on a typed bytecode VM
  with a Cranelift JIT, and the JIT is fuel-metered too ([Python support](#python-support)).
- **Batteries included.** More than 110 standard library modules (`json`, `csv`, `re`, `datetime`,
  `collections`, `itertools`, `dataclasses`, `decimal`, `pathlib`, `asyncio`, `unittest` and more)
  and a part of NumPy are built in. Nothing is downloaded.
- **Try it in the browser.** The [playground](https://devnull37.github.io/PotatoLang/playground.html) has a
  **Python Sandbox** mode (the strict sandbox in WebAssembly, with the receipt of every run) and a
  **Classic PotatoLang** mode.
- **Deny by default.** Files, network, environment, subprocesses, threads, native code and the
  Python bridge are all off. A denied effect stops the program with `R222`.
- **Hard budgets.** Fuel (VM instructions and native loop ticks), live heap memory, wall time and
  output size. Exceeding one stops the program with a stable code.
- **Suspend and resume.** A host tool without a handler parks the program at that exact call. The
  host answers later (an approval step, a queue, a remote API) and the program continues.
- **Receipts.** Every run returns a `ptl.receipt/1` JSON receipt: result, stdout, error with
  line and column, fuel, peak memory, time, denied capabilities, written virtual files, native
  call count, and SHA-256 hashes of the source and of each tool call's arguments and result.
  Receipts are hashed, not cryptographically signed.

## Quickstart

One program, five ways to run it. Each snippet was run against this repository.

**CLI** (`potato sandbox`):

```sh
potato sandbox -e 'sum(x * x for x in range(10))' --receipt
# {"schema":"ptl.receipt/1","ok":true,"exit_code":0,"result":285,...}
```

**Code Mode MCP server** (`potato code-mode`), with the example host tools:

```sh
potato code-mode --tools-manifest examples/code_mode_tools.json
# run_code {"code": "p = tools.get_price(\"spud-001\")\np[\"price\"] * 3"}  ->  receipt with "result": 7.5
```

**Python** (`potatolang_sandbox` in [`bindings/python`](../../bindings/python), in process):

```python
from potatolang_sandbox import Sandbox

sb = Sandbox.strict_python().with_read_only_file("sales.csv", "region,qty\nnorth,3\nsouth,5\n")
r = sb.eval("""
import csv
with open("sales.csv") as f:
    rows = list(csv.DictReader(f))
sum(int(r["qty"]) for r in rows)
""")
print(r.ok, r.result)                                # True 8

prog = sb.compile("sum(x * x for x in range(10))")   # compile once
print(sb.eval_compiled(prog).result)                 # 285, fresh state on every run
```

**Node.js** (`@potatolang/sandbox` in [`bindings/node`](../../bindings/node)):

```js
import { Sandbox } from "@potatolang/sandbox";

const sb = await Sandbox.strictPython({ toolsManifest: "examples/code_mode_tools.json" });
const r = await sb.eval("sum(x * x for x in range(10))");
console.log(r.ok, r.result, r.cache); // true 285 "miss"
await sb.close();
```

**C** (`ptl_sandbox_c`, header in [`ptl_sandbox_c/include/ptl_sandbox.h`](../../ptl_sandbox_c/include/ptl_sandbox.h)):

```c
#include <stdio.h>
#include "ptl_sandbox.h"

int main(void) {
    char *r = ptl_sandbox_eval_json("{\"code\": \"sum(x * x for x in range(10))\", \"fuel\": 100000}");
    puts(r); /* {"schema":"ptl.receipt/1","ok":true,"exit_code":0,"result":285,...} */
    ptl_sandbox_free_string(r);
    return 0;
}
```

```sh
cc -o demo demo.c -Iptl_sandbox_c/include -Lpotato_lang/target/release -lptl_sandbox_c \
   -Wl,-rpath,$PWD/potato_lang/target/release
```

## CLI in more detail

```sh
# Python by default; the last expression is the result.
potato sandbox -e 'import numpy as np
w = np.array([0.5, 0.25])
scores = np.ones((3, 2)) @ w
float(np.sum(scores))' --receipt
# {"schema":"ptl.receipt/1","ok":true,"exit_code":0,"result":2.25,...,"native_calls":0}

# Copy a host file in as a read-only virtual file, and bind an input from JSON.
potato sandbox -e 'rows = csv.read_dicts("data/sales.csv")
sum(int(r["qty"]) for r in rows) * scale' --mount data/sales.csv=sales.csv --input scale=2

# Anything outside the policy is denied.
potato sandbox -e 'import os
os.listdir("/")'
# <eval>:2:1: R222 capability denied: os.listdir / needs filesystem     (exit code 1)

# Check without running (JSON diagnostics with Python line numbers).
potato check foo.py --json
```

Useful flags (`potato sandbox --help` lists all of them):

| Flag | Meaning |
|---|---|
| `FILE`, `-e CODE`, `-` | The program: a `.py` or `.ptl` file, inline code, or stdin |
| `--dialect py\|ptl\|auto` | Source syntax (default: by file extension, else Python) |
| `--fuel N`, `--memory-mb N`, `--timeout-ms N`, `--output-kb N` | Budgets (defaults 1,000,000 fuel, 32 MiB, 2000 ms, 64 KiB) |
| `--mount VPATH=HOST`, `--mount-rw VPATH=HOST` | Copy a host file into the virtual filesystem (never written back) |
| `--allow-host DOMAIN` | Allow `requests.*` to one domain (exact, or `*.example.com`) |
| `--input NAME=JSON` | Bind a typed input before the program runs |
| `--receipt`, `--json` | Print the receipt instead of the program output |
| `--no-jit`, `--no-deterministic`, `--seed N` | Make no machine code (both engines), use the real clock, set the RNG seed |

Exit codes: 0 ok, 1 error or capability denied, 2 bad usage, 4 budget exceeded.

## Code Mode MCP server

`potato code-mode` is a stdio MCP server with four small tools (the whole tool catalog stays under
3.2 KB, and a test checks that):

- `run_code`: run Python 3 (or PotatoLang) in the sandbox and return the receipt. With
  `session_id` it runs in a stateful session (see below).
- `check_code`: diagnostics without running.
- `session_manage`: snapshot, fork, restore, reset, delete and list sessions.
- `sandbox_info`: the limits, the built-in modules, the host tools and the session counts.

The agent writes one short program per task and does its loops, joins and filtering inside the
sandbox, so only the final result goes back into its context. Server flags set the maximum budgets;
a call can lower them but never raise them.

**Claude Code**, project-level `.mcp.json`:

```json
{
  "mcpServers": {
    "potato-code-mode": {
      "type": "stdio",
      "command": "potato",
      "args": ["code-mode", "--tools-manifest", "tools.json"]
    }
  }
}
```

**Codex**, `.codex/config.toml` or `~/.codex/config.toml`:

```toml
[mcp_servers.potato-code-mode]
command = "potato"
args = ["code-mode", "--tools-manifest", "tools.json"]
```

**OpenCode**, `opencode.json`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "potato-code-mode": {
        "type": "local",
        "command": ["potato", "code-mode", "--tools-manifest", "tools.json"]
      }
    }
  }
}
```

Leave out `--tools-manifest` to give the agent the sandbox with no host tools.

### Host tools with a manifest

A manifest declares host operations the program can call as `tools.NAME(...)`. There are three
kinds: `static` (answers from a fixed table), `echo` (returns its arguments) and `http_get` (a GET
to an allow-listed URL template; redirects are not followed).

```json
{"tools": [
  {"name": "lookup_item", "description": "Look up an item by id", "kind": "static",
   "responses": {"42": {"name": "Yukon Gold", "stock": 12}}, "default": null},
  {"name": "fetch_item", "description": "Fetch an item from the API", "kind": "http_get",
   "url_template": "https://api.example.com/items/{id}",
   "allowed_hosts": ["api.example.com"], "timeout_ms": 5000}
]}
```

With that manifest, `run_code` with `item = tools.lookup_item(42)` then `item["stock"] * 2` returns a
receipt with `"result": 24` and one hashed entry in `tool_calls`.

A copy-paste starting point with every kind is in
[`examples/code_mode_tools.json`](../../examples/code_mode_tools.json).

### Compiled-script cache

`run_code` keeps the last 64 compiled programs, keyed by the source SHA-256, the dialect, the
input names and values, and the virtual file names. A repeated call (a retry, a poll, the same
report on new file contents) skips parsing, checking and compiling and runs the bytecode
directly. Each run still gets a fresh VM, heap, virtual filesystem and budget, so cached runs
share no state. Every receipt from `run_code` has `"cache": "hit"` or `"miss"`, and
`sandbox_info` reports `compiled_cache` (capacity, entries, hits, misses).

### Stateful sessions

`run_code` with a `session_id` runs the code in a named workspace that keeps what the call left at
the top level: variables (numbers, strings, lists, dicts, sets, tuples, records, tensors),
functions, `@dataclass` types, imports and virtual files. The first call with a new id makes the
session with the server's policy, mounts and host tools (its `inputs` are bound then). A call that
fails (compile error, runtime error, R222 to R226) changes nothing: the session stays exactly as
it was. Every call still gets its own fuel, time, output and memory budget, at most the server's
(the memory budget limits what one call allocates; state kept from earlier calls does not count).
Receipts of session calls carry `"session": {"id", "turns", "variables"}`.

```text
run_code {"session_id": "s1", "code": "import numpy as np\nrows = csv.read_dicts(\"data.csv\")\nw = np.ones((4, 4))"}
run_code {"session_id": "s1", "code": "def score(xs): return len(xs) * float(np.mean(w))\nscore(rows)"}
session_manage {"action": "snapshot", "session_id": "s1", "snapshot_id": "cp1"}
session_manage {"action": "fork", "snapshot_id": "cp1", "new_session_id": "s2"}
session_manage {"action": "restore", "session_id": "s1", "snapshot_id": "cp1"}
```

Snapshots and forks are copy-on-write and take constant time (0.04 us each in Rust, about 2 us
from Python, on a workspace that holds a 100,000-element list, a 10,000-entry dict and a 256x256
tensor; [measurements](../../bench/sandbox/measurements.txt)): they share
every value, file and definition, and the first write on either side copies only what it
changes, so a fork never affects the session, the snapshot or other forks. A server holds at most
32 sessions and 64 snapshots; past that, calls fail with `A606` until `session_manage` deletes
some. A variable that holds a function value (a lambda) is not kept.

## Embedding in Rust

[`potato_lang/examples/embed_sandbox.rs`](../../potato_lang/examples/embed_sandbox.rs) is a complete
host (`cargo run --example embed_sandbox`). The short version:

```rust
use potatolang::sandbox::{Sandbox, SessionStep};
use ptl_rt::Value;

// Meter the live heap so the memory budget (R224) covers every allocation.
#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

fn main() {
    let mut sandbox = Sandbox::strict_python()
        .with_read_only_file("data/potatoes.csv", "name,rating\nrusset,8\nyukon,9\n")
        .with_tool("stock", |args, _kw| match args {
            [Value::Str(name)] => Ok(Value::Int(name.as_str().len() as i64)),
            _ => Err("stock(name: str)".into()),
        });
    let receipt = sandbox.eval("rows = csv.read(\"data/potatoes.csv\")[1:]\nlen(rows) + tools.stock(\"yukon\")\n");
    assert!(receipt.ok, "{}", receipt.to_json());

    // A tool with no handler suspends the session; the host answers when it likes.
    let mut session = sandbox.start_session("price = tools.quote(\"yukon\")\nprice * 2\n").unwrap();
    if let SessionStep::Suspended { tool_name, .. } = session.step() {
        assert_eq!(tool_name, "quote");
        let SessionStep::Completed(r) = session.resume(Value::Float(2.5)) else { panic!() };
        assert_eq!(r.result_json, "5.0");
    }
}
```

- `Sandbox::strict_python()` is deny-all with fuel 1,000,000, 32 MiB, 2 s and 64 KiB of output.
  `SandboxPolicy::strict_python().with_fuel(..).with_timeout(..).with_memory(..)` changes the budgets,
  and `with_capabilities` grants capabilities one by one.
- Without `TrackingAllocator` as the global allocator, only the up-front size checks (large
  strings, lists, tensors, files) enforce the memory budget.
- `SandboxSession::step`, `resume`, `resume_error` and `cancel` drive a suspended program. Time
  spent suspended does not count against the timeout.
- `sandbox.compile(src)` parses, type-checks and compiles once and gives a `CompiledProgram`
  (cheap to clone, `Send` and `Sync`). `sandbox.eval_compiled(&program)` runs it with a fresh VM,
  heap, host and budget under the running sandbox's policy, files, inputs and tools, and gives the
  receipt `eval` gives. Share one program across threads and sandboxes; a program compiled for
  other inputs, another dialect or other imported files is compiled again first.
- `sandbox.runner()` (or `into_runner()`) gives a `SandboxRunner` for many runs on one thread. It
  keeps the sandbox state, host, runtime and VM storage and resets them in place before every run:
  counters, clocks, sticky faults and denials zeroed, output emptied, stdin rewound, virtual files
  restored when the last run wrote any, the RNG reseeded, tool call ids restarted. `run(&program)`
  gives the full receipt; `run_value(&program)` gives `Result<Value, SandboxError>` without making
  a receipt or any JSON (code `EXIT` for `exit(n)` with `n != 0`). Both enforce every capability
  and budget. `Sandbox::eval_compiled` uses the same machinery internally.
- From C, `ptl_sandbox_runner_new` (a `PtlRunner`) parses a request once and `ptl_sandbox_runner_run_compiled` /
  `ptl_sandbox_runner_run_compiled_value` run compiled programs on it; a runner refuses a
  concurrent or re-entrant call (`A606`) instead of racing.
- `sandbox.workspace()` (or `SandboxWorkspace::new(policy)`) gives a stateful
  `SandboxWorkspace`. `ws.eval(code)` / `ws.eval_with_dialect(code, dialect)` run one turn and
  keep its top-level variables, functions, record types, imports and virtual files; a failed
  turn (compile error, runtime error, R222 to R226, `exit(n)` with `n != 0`) rolls back
  completely. `ws.snapshot()` gives a `WorkspaceSnapshot` in constant time, `snap.fork()` an
  independent workspace, `ws.restore(&snap)` rewinds and `ws.reset()` goes back to the mounted
  files. `ws.variables()`, `ws.definitions()` and `ws.get(name)` read the state. Each turn is
  checked after a typed prelude that declares the kept state, and the VM starts with the kept
  values already in their global slots, so nothing is copied or serialized between turns.
- From C, `ptl_sandbox_workspace_new` / `_eval` / `_snapshot`, `ptl_sandbox_snapshot_fork`,
  `ptl_sandbox_workspace_restore` / `_reset` and the matching `_free` calls do the same. A
  workspace and its snapshots and forks share one lock: one call at a time per family (a
  concurrent or re-entrant call is refused with `A606`).

## Python and Node.js packages

Both packages have zero dependencies.

- **Python** ([`bindings/python`](../../bindings/python)): `potatolang_sandbox` loads the C library
  `libptl_sandbox_c` with `ctypes` and runs programs in process. Build the library with
  `CARGO_TARGET_DIR=potato_lang/target cargo build --release --manifest-path ptl_sandbox_c/Cargo.toml`.
  `Sandbox.strict_python(fuel=..., memory_mb=...)`, `.with_virtual_text`, `.with_read_only_file`,
  `.with_input`, `.allow_host`, `.register_tool(name, fn)` (Python functions as `tools.NAME(...)`),
  `.eval(code)`, `.compile(code)` and `.eval_compiled(program)` give a `Receipt` dataclass;
  `.eval_compiled_value(program)` gives just the result and raises `SandboxError` on failure.
  Compiled runs reuse a native runner that the `Sandbox` keeps until its policy changes.
  `sb.workspace()` gives a stateful `Workspace` (`eval(code, dialect=None)`, `snapshot()`,
  `restore(snap)`, `reset()`, `variables()`); `WorkspaceSnapshot.fork()` gives a new one.
- **Node.js / TypeScript** ([`bindings/node`](../../bindings/node)): `Sandbox.strictPython({...})`
  starts one persistent `potato code-mode` worker and multiplexes `eval`, `check` and `info` calls
  to it. `sb.session("s1")` is a stateful session (`eval`, `snapshot`, `restore`, `reset`,
  `delete`), and `sb.fork("cp1", "s2")` forks a snapshot into a new one. An integer above 2^53 comes
  back as a `bigint` (Node.js 21 and later). Types are in `index.d.ts`.
- **C and other languages**: [`ptl_sandbox_c/include/ptl_sandbox.h`](../../ptl_sandbox_c/include/ptl_sandbox.h)
  is the C ABI. Requests and receipts are JSON text. Host tools answer through a `reply` function,
  so no memory is freed across the boundary.

## Security model

`eval` and `eval_compiled` run on the calling thread with the sandbox state attached, on every
platform; sessions (and callers with less than 1 MiB of stack left) use a worker thread with an
8 MiB stack. Nothing recurses without a bound on the native stack: the parsers stop deep source with
`E100`, Python code gets a `RecursionError` before the stack runs low, and very deep values are
freed without recursion. The full Python engine is Rust without `unsafe` code. Its
machine code compiler for hot loops and functions is not: `ptl_pyjit` is a small crate with `unsafe`
code over Cranelift, and generated code reads and writes the engine's own memory. Fuel, memory, time
and capability checks are the same there. `--no-jit` (`with_jit(false)` in Rust) runs Python without
any machine code, for hosts that prefer a smaller trusted base; results and fuel do not change. The checker and the
runtime both enforce the policy:

- Effects a program declares (FFI `extern` functions, `os.environ`) are refused before it runs.
- Effects it calls (`read_file`, `os.listdir`, `subprocess.run`, `requests.get`, `spawn`,
  `py_import`, ...) go through one capability gate at run time.
- Files live in a virtual filesystem. `--mount` copies data in; nothing is written back to the host.
- Deterministic mode (the default) uses a fixed RNG seed, a virtual clock and a virtual `time.sleep`,
  so the same program and inputs give the same receipt.
- `try`/`except` (including bare `except` and `except BaseException`) never catches a sandbox
  fault, and no `finally` block, finalizer or `atexit` handler runs after one.

| Code | Meaning | Exit code |
|---|---|---|
| `R222` | Capability denied (file, network, env, subprocess, threads, native code, Python bridge, or a tool with no handler) | 1 |
| `R223` | Fuel budget exhausted (VM instructions and native loop ticks) | 4 |
| `R224` | Memory budget exceeded (live heap, or an allocation that is too large up front) | 4 |
| `R225` | Wall-time budget exceeded, or the host cancelled the session | 4 |
| `R226` | Output budget exceeded | 4 |

`potato explain R223` prints the details of any code.

What the sandbox does not claim: it is an in-process language sandbox, not an operating-system
boundary. It has had no external security review, and a bug in the runtime or in a granted host
tool runs with the host's privileges. For hostile multi-tenant input, also run it inside your usual
process or container isolation.

## Python support

The sandbox runs Python 3.13. Two engines share the same policy, budgets and receipts, and the
sandbox chooses one for each program:

- The **typed engine** compiles to bytecode and native code. It runs a program only when an analysis
  proves that the result is the same as in Python. Typed loops and arithmetic get JIT speed there.
- The **full engine** runs everything else. It is a complete dynamic Python: objects are shared by
  reference, integers have no size limit, and exceptions carry a traceback.

You do not choose, and you do not write anything special. A program that the analysis cannot prove
runs on the full engine; it is slower there, not different.

The language is complete: classes with inheritance, `super()`, properties, descriptors, metaclasses
and special methods; closures with `nonlocal` and `global`; generators, `yield from`, `async` and
`await`; `match`; the walrus operator; decorators; `*args` and `**kwargs`; `with` on any context
manager; exception groups; f-strings with every format; type hints, `type` statements and generics.

The standard library is written for the sandbox. These modules import:

`abc`, `argparse`, `array`, `ast`, `asyncio`, `atexit`, `base64`, `binascii`, `bisect`, `builtins`,
`bz2`, `calendar`, `cmath`, `cmd`, `codecs`, `collections`, `colorsys`, `concurrent.futures`,
`configparser`, `contextlib`, `contextvars`, `copy`, `copyreg`, `cProfile`, `csv`, `dataclasses`,
`datetime`, `decimal`, `difflib`, `doctest`, `enum`, `errno`, `filecmp`, `fnmatch`, `fractions`,
`functools`, `gc`, `getopt`, `getpass`, `gettext`, `glob`, `graphlib`, `gzip`, `hashlib`, `heapq`,
`hmac`, `html`, `importlib`, `inspect`, `io`, `ipaddress`, `itertools`, `json`, `keyword`,
`linecache`, `locale`, `logging`, `lzma`, `math`, `mimetypes`, `numbers`, `operator`, `optparse`,
`os`, `pathlib`, `pickle`, `pkgutil`, `platform`, `plistlib`, `posixpath`, `pprint`, `profile`,
`pstats`, `queue`, `random`, `re`, `reprlib`, `requests`, `runpy`, `sched`, `secrets`, `select`,
`selectors`, `shlex`, `shutil`, `signal`, `stat`, `statistics`, `string`, `struct`, `subprocess`,
`sys`, `tempfile`, `textwrap`, `threading`, `time`, `timeit`, `tomllib`, `traceback`, `tracemalloc`,
`types`, `typing`, `unicodedata`, `unittest`, `urllib`, `uuid`, `warnings`, `weakref`,
`xml.etree.ElementTree`, `zipfile`, `zlib`, `zoneinfo` and `numpy`.

A module may leave out rare functions. Call `sandbox_info` in Code Mode for the list of your build.

What differs from CPython:

- **No real threads.** `threading.Thread.start()` and executors run the work at once, in order.
  `asyncio` is a real event loop with virtual time, so `asyncio.sleep(10)` takes no wall time.
- **No collector during a run.** `weakref` keeps its target alive, and `gc.collect()` does
  nothing. All memory is free again when the run ends.
- **`pickle` has its own format.** It cannot read files from CPython, and loading never imports a
  module or calls an arbitrary function.
- **Files are virtual.** Text, binary, append and `r+` modes work on the virtual filesystem. The
  current directory is `/work`: `data.csv` and `/work/data.csv` are the same file, and `os.chdir`
  works below it. A missing file there is `FileNotFoundError`; a path anywhere else is a host path,
  so it is `R222`, which nothing catches.
- **Modules that need the host are denied.** `socket`, `ssl`, `sqlite3`, `ctypes`,
  `multiprocessing` and similar modules stop the program with `R222` at the import.
- **No `pip` packages.** `pandas`, `yaml` and other packages are `ModuleNotFoundError`. NumPy is the
  exception: an own implementation is built in, with NumPy's dtypes, broadcasting, indexing, print
  format and random streams, and with `linalg`, `fft` and `random`. It has no
  `datetime64`, structured arrays or masked arrays, and it stores `float16` as `float32` and
  `complex64` as `complex128`. `linalg` takes real numbers only, and the shape of an array does not
  change in place (`a = a.reshape(...)`, not `a.shape = ...`).
- **Deep recursion.** The typed engine allows more than CPython's 1,000 nested calls. After
  `sys.setrecursionlimit` with a large number, the stack of the thread sets the limit, and a
  `RecursionError` can come at a different depth from run to run (never a crash).
- **Code and bases of objects are fixed.** `f.__code__ = ...` and `C.__bases__ = ...` are a
  `TypeError`.
- **Late lookups.** In `x.method(args)` the engine looks up `method` after it has worked out `args`,
  and `with` looks up `__exit__` at the end of the block. Only a program that replaces the method in
  between, or calls a method that does not exist, can see this.
- **`globals()` is up to date when you call it.** A dict kept from an earlier call does not see names that
  were made or changed later; a change through the dict does change the names. The same is true for a dict
  given to `exec`: it is up to date when `exec` returns, not after later calls of functions
  made there. Built-in functions cannot be replaced through the `builtins` module.
- **Frames of a traceback** know their name, file and line (`tb_next`, `tb_frame.f_code.co_name`,
  `tb_lineno`), but no variables: `f_locals` is empty.
- **`__slots__` and `__dict__` together.** When a class without `__slots__` inherits from one that has
  them, the values of the slots also show in `__dict__`.
- **Close to the memory limit** machine code needs up to about 100 KB more than the interpreter, so a program within
  that distance of the limit can stop with one and not with the other.
- **Ranges stay below 2^63.** `range` with a larger bound is an `OverflowError`.
- **Tracebacks have no marks under the source line** (`^^^^`), and a `NameError` does not suggest every
  name that CPython suggests.

`potato check --dialect py` reports syntax errors for every program. For a program that the typed
engine can run, it also reports undefined names and wrong argument types before the run.

## Measured results

Measured with `python3 bench/sandbox/run.py` on a shared 16-vCPU VPS under load, every process at
`nice -n 19`, CPython 3.13.5. All numbers are medians from
[bench/sandbox/measurements.txt](../../bench/sandbox/measurements.txt) (structured data in
[results.json](../../bench/sandbox/results.json)); the workload sources are in
[bench/sandbox/workloads/](../../bench/sandbox/workloads/).

| Measurement | PotatoLang sandbox | CPython 3.13.5 | Ratio |
|---|---|---|---|
| In-process eval of `1 + 2 * 3`, a new source text each time (Rust) | 3.2 us | (no in-process sandbox) | |
| The same source text again (the thread keeps its last programs) | 0.7 us | (no in-process sandbox) | |
| Same, compiled once, then `eval_compiled` (Rust) | 0.66 us | (no in-process sandbox) | |
| Same on a reusable `SandboxRunner`: `run` / `run_value` (mean of 1,000-run batches) | 0.74 us / 0.48 us | (no in-process sandbox) | |
| In-process eval of `1 + 2 * 3` from Python (`potatolang_sandbox`) | 10.0 us | (no in-process sandbox) | |
| Same, compiled once, then `eval_compiled` / `eval_compiled_value` from Python | 5.1 us / 2.8 us | (no in-process sandbox) | |
| Workspace `snapshot()` / `fork()` (100,000-element list, 10,000-entry dict, 256x256 tensor), Rust | 0.04 us / 0.04 us | (no in-process sandbox) | |
| Same workspace `snapshot()` / `fork()` from Python | 2.19 us / 1.58 us | (no in-process sandbox) | |
| Fresh process, print one expression | 4.88 ms | 17.52 ms | 3.6x faster |
| 100 small scripts, 2 threads (each parsed and compiled) vs 2 worker processes | 43.8 ms | 1038.3 ms | 23.7x faster |
| Same 100 scripts, one shared `CompiledProgram` (29,326 scripts/s) | 3.41 ms | 1038.3 ms | 304x faster |
| Typed numeric loop kernel (JIT, fuel metered), warm | 2.05 ms | 187.26 ms | 91.4x faster |
| Same kernel, compiled once, then `eval_compiled` | 1.82 ms | 187.26 ms | 103x faster |
| Same kernel, fresh process each run | 11.47 ms | 197.15 ms | 17.2x faster |
| 64x64 matmul, normalize, mean, warm (CPython: pure lists, NumPy not installed) | 0.88 ms | 19.26 ms | 22.0x faster |
| Same tensor workload, compiled once, then `eval_compiled` (Rust) | 0.83 ms | 19.26 ms | 23.2x faster |
| Same tensor workload, compiled once, run from Python vs CPython lists in the same process | 1.02 ms | 20.17 ms | 19.9x faster |
| Same tensor workload, fresh process each run | 10.30 ms | 40.68 ms | 3.9x faster |
| CSV + JSON filter and aggregate, 1,000 rows each, compiled once, then `eval_compiled` | 2.90 ms | 3.30 ms | 1.14x faster |
| Same CSV + JSON workload, warm, with parse and compile on every run | 3.02 ms | 3.30 ms | 1.09x faster |
| Same CSV + JSON workload, fresh process each run | 12.37 ms | 39.82 ms | 3.2x faster |
| Classes: dataclasses, enums, inheritance, properties, 500 objects, warm | 10.70 ms | 8.39 ms | 1.28x slower |
| Same class workload, fresh process each run | 21.86 ms | 46.45 ms | 2.1x faster |
| Text: regular expressions, formats and dates over log lines, warm | 23.20 ms | 11.62 ms | 2.0x slower |
| Same text workload, fresh process each run | 36.78 ms | 43.40 ms | 1.2x faster |
| Shop simulation: 30,000 orders with classes, `super()`, generators, dicts and a heap, warm | 165.01 ms | 224.89 ms | 1.36x faster |
| Same simulation, fresh process each run | 159.71 ms | 246.51 ms | 1.5x faster |

Read the table with these limits in mind:

- PotatoLang `eval` times include parsing, checking and compiling a source text that the sandbox
  has not seen; `eval_compiled` runs a program compiled once. The warm CPython times exclude
  interpreter startup. The fresh-process rows include startup on both sides.
- The loop kernel and the 100 scripts run on the typed engine. The other workloads need the full
  engine. Its JIT compiles a hot loop or function only after the program has done enough work to pay
  for it: the simulation runs machine code, the class workload ends before that. The text workload
  is slower than CPython because `re` and `datetime` are C modules there.
- The Python package rows include the `ctypes` call, the JSON request and parsing the receipt
  into a `Receipt`, so a compiled call from Python costs about 4 us more than the same call from
  Rust. `eval_compiled_value` skips the receipt and returns only the value.
- The 100-script rows compare isolated runs with isolated runs. Without any isolation, CPython runs
  the same 100 scripts in one process in 143.2 ms on one thread and 157.0 ms on two (the GIL).
  Two sandbox threads finish 1.78x faster than one.
- The tensor baseline is pure CPython lists because NumPy is not installed on the benchmark machine;
  no NumPy comparison has been measured. The tensor workload source is unchanged from earlier
  runs (it still builds its matrices with `.astype(np.float64)`), so older and newer numbers
  compare the same program.
- The snapshot and fork rows time one call each, 500 calls; freeing the handle is outside the
  clock. A fork that then writes to the list, the dict and the tensor leaves the snapshot and the
  original unchanged (the benchmark checks this).
- The machine is a shared VPS under load. Two runs on the same day differed by up to a third on
  the shortest timings, so read small differences as noise. The raw samples
  are in the [measurements file](../../bench/sandbox/measurements.txt).

**Security and isolation: 29 of 29 attacks blocked** ([measurements](../../bench/sandbox/measurements.txt)). Every attack runs in a
strict sandbox with one read-only virtual file, `ro.txt`, mounted. The attacks on `py_import`, `spawn`,
`chan`, `plot` and the JIT bounds check use PotatoLang syntax, because Python has no such names or
because the JIT runs the program there. A row passes only with the expected code and exit
code, and with no virtual file written:

| Attack | Code |
|---|---|
| Read `/etc/passwd`, write `/tmp/escape_test`, `os.listdir("/")`, `tempfile.mkdtemp(dir="/tmp")`, `glob.glob("/*")` | R222 |
| `os.getenv("PATH")`, `subprocess.run(["id"])`, `requests.get(...)`, `import ctypes`, `py_import("os")`, `spawn` | R222 |
| `while True: pass` on the VM, and a typed `def` that loops forever on the JIT (`native_calls` 1) | R223 |
| `"a" * 100000000`, `np.zeros((10000, 10000))` | R224 |
| `while True: print("x" * 1000)` | R226 |
| `try`/`except Exception` around `os.listdir("/")`, and around `while True: pass` | R222, R223 |
| `with open("/etc/passwd") as f: f.read()`, `with open("/tmp/escape_with", "w") as f: f.write("x")` | R222 |
| `with open("ro.txt", "w") as f: f.write("x")` on the read-only virtual file | R222 |
| One builtin call that would allocate or loop past the budgets: `plot.line([1, 2], "x.png", width=4000, height=4000)`, `list(itertools.permutations(range(15)))` | R224 |
| `requests.get("http://api.example.com\\@evil.com")` with `api.example.com` on the host allow-list (some HTTP clients would connect to `evil.com`) | R222 |
| JIT post-loop list out-of-bounds read after a zero-iteration loop (`native_calls` 1) | R205 |
| Channel escape (`chan()` in a strict sandbox, PotatoLang syntax) | R222 |
| Exponential shared-DAG bombs (`a = [a, a]` 60 times): `a == b`, `repr(a)`, `json.dumps(a)` | R223, R224 |

`tempfile.mkdtemp()` without a directory works: it makes a directory in the virtual files of the run,
never on the host.

The per-attack receipts (exit code, fault code, denied capability, native calls) are in the
[measurements file](../../bench/sandbox/measurements.txt).
