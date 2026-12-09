# Sandbox and Code Mode

PotatoLang ships a deny-by-default sandbox written in Rust. It runs standard Python 3 syntax (and
classic PotatoLang `.ptl`) in-process, with no CPython, no containers and no `pip install`. Use it
to run code that an AI agent wrote, to give an agent "Code Mode" (write one short program instead
of calling twenty tools), for fast data and tensor scripts, and for evaluation harnesses that need
reproducible, metered runs.

## Why use it

- **Fast to start.** A strict in-process `Sandbox::eval` of a small expression takes a median of
  52 us (1.9 us with `eval_compiled`), and a fresh `potato sandbox` process takes 4.9 ms, against
  17.4 ms for a fresh `python3`
  ([measurements](../../bench/sandbox/measurements.txt)).
- **Python syntax, compiled.** Programs are type-checked and run on a bytecode VM. Typed `def`
  functions run as native code through a Cranelift JIT, and the JIT is fuel-metered too.
- **Batteries included.** `json`, `csv`, `re`, `math`, `random`, `hashlib`, `base64`, `uuid`,
  `datetime` and `numpy`-style SIMD tensors are built in. Nothing is downloaded.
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

## CLI quickstart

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
| `--no-jit`, `--no-deterministic`, `--seed N` | Run on the VM only, use the real clock, set the RNG seed |

Exit codes: 0 ok, 1 error or capability denied, 2 bad usage, 4 budget exceeded.

## Code Mode MCP server

`potato code-mode` is a stdio MCP server with three small tools (the whole tool catalog stays under
2 KB, and a test checks that):

- `run_code`: run Python 3 (or PotatoLang) in the sandbox and return the receipt.
- `check_code`: diagnostics without running.
- `sandbox_info`: the limits, the built-in modules and the host tools.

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

## Python and Node.js packages

Both packages have zero dependencies.

- **Python** ([`bindings/python`](../../bindings/python)): `potatolang_sandbox` loads the C library
  `libptl_sandbox_c` with `ctypes` and runs programs in process. Build the library with
  `CARGO_TARGET_DIR=potato_lang/target cargo build --release --manifest-path ptl_sandbox_c/Cargo.toml`.
  `Sandbox.strict_python(fuel=..., memory_mb=...)`, `.with_virtual_text`, `.with_read_only_file`,
  `.with_input`, `.allow_host`, `.register_tool(name, fn)` (Python functions as `tools.NAME(...)`),
  `.eval(code)`, `.compile(code)` and `.eval_compiled(program)` give a `Receipt` dataclass.
- **Node.js / TypeScript** ([`bindings/node`](../../bindings/node)): `Sandbox.strictPython({...})`
  starts one persistent `potato code-mode` worker and multiplexes `eval`, `check` and `info` calls
  to it. Types are in `index.d.ts`.
- **C and other languages**: [`ptl_sandbox_c/include/ptl_sandbox.h`](../../ptl_sandbox_c/include/ptl_sandbox.h)
  is the C ABI. Requests and receipts are JSON text. Host tools answer through a `reply` function,
  so no memory is freed across the boundary.

## Security model

`eval` and `eval_compiled` run on the calling thread, on a 256 MiB stack that each thread reserves
once (x86-64 Linux; other platforms use a worker thread with the same stack), with the sandbox
state attached; sessions run on a worker thread. The checker and the runtime both enforce the
policy:

- Effects a program declares (FFI `extern` functions, `os.environ`) are refused before it runs.
- Effects it calls (`read_file`, `os.listdir`, `subprocess.run`, `requests.get`, `spawn`,
  `py_import`, ...) go through one capability gate at run time.
- Files live in a virtual filesystem. `--mount` copies data in; nothing is written back to the host.
- Deterministic mode (the default) uses a fixed RNG seed, a virtual clock and a virtual `time.sleep`,
  so the same program and inputs give the same receipt.
- `try`/`except` (including bare `except` and `except Exception`) never catches a sandbox fault.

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

Supported: indentation blocks, `def` with optional type hints (typed functions run on the JIT),
nested `def` (lifted to the top level; the outer names they read are passed in, and lists or dicts
they change are written back), bare assignment, Python truthiness, value-returning `a or b` and
`a and b` (the right side runs only when needed), `if`/`elif`/`else`, `for`/`while` with
`break`/`continue`, list, dict and set literals and comprehensions, generator expressions in calls,
`lambda`, keyword and default arguments, tuple unpacking, slicing, f-strings and `str.format`,
`@dataclass` classes with typed fields, `try`/`except`/`raise`, `with open(path, mode) as f` on
virtual files (`r`, `w`, `a`; `read`, `readline`, `readlines`, iteration, `write`, `writelines`,
`json.load`/`json.dump`, `csv.reader`/`csv.DictReader`/`csv.writer`, `print(..., file=f)`),
`import numpy as np` (mapped onto built-in tensors), the modules listed above plus `collections`
(`Counter`, `defaultdict`), `itertools`, `statistics`, `functools.reduce` and `string`, and
`tools.NAME(...)` for host tools.

`open()` uses the same rules as `read_file`/`write_file`: paths outside the virtual filesystem and
writes to read-only mounts are R222, and file contents count against the memory budget (R224).

Not supported yet (each gives a clear error with the Python line number):

- classes with methods (only `@dataclass` classes with typed fields), `global`/`nonlocal`
- `yield` and generators, `async`/`await`, `with` on anything but `open()`, `match`, the walrus
  operator `:=`, `*args`
- binary files (`"rb"`, `"wb"`) and read-write (`"r+"`) files, modules outside the built-in list,
  `datetime.date`
- a nested `def` that changes an outer list or dict cannot be called inside a lambda,
  comprehension, `or`/`and`, conditional expression, `elif` or `while` condition
- NumPy is a subset mapped onto the built-in tensors; float tensors use the ptl default `f32`
  (`np.arange(0.0, 1.0, 0.25)` and `np.linspace` too) unless you pass `dtype=np.float64`
- No `pip` packages inside the sandbox (the Python bridge is a denied capability)

## Measured results

Measured with `python3 bench/sandbox/run.py` on a shared 16-vCPU VPS under load, every process at
`nice -n 19`, CPython 3.13.5. All numbers are medians from
[bench/sandbox/measurements.txt](../../bench/sandbox/measurements.txt) (structured data in
[results.json](../../bench/sandbox/results.json)); the workload sources are in
[bench/sandbox/workloads/](../../bench/sandbox/workloads/).

| Measurement | PotatoLang sandbox | CPython 3.13.5 | Ratio |
|---|---|---|---|
| In-process eval of `1 + 2 * 3` | 51.9 us | (no in-process sandbox) | |
| Same, compiled once, then `eval_compiled` | 1.90 us | (no in-process sandbox) | |
| Fresh process, print one expression | 4.89 ms | 17.37 ms | 3.6x faster |
| 100 small scripts, 2 threads (one sandbox each) vs 2 worker processes | 114.1 ms | 1085.3 ms | 9.5x faster |
| Same 100 scripts, one shared `CompiledProgram` | 9.45 ms | 1085.3 ms | 115x faster |
| Typed numeric loop kernel (JIT, fuel metered), warm | 8.71 ms | 178.06 ms | 20.4x faster |
| 64x64 matmul, normalize, mean, warm (CPython: pure lists, NumPy not installed) | 0.84 ms | 18.70 ms | 22.3x faster |
| CSV + JSON filter and aggregate, 1,000 rows each, warm | 5.03 ms | 2.96 ms | 1.7x slower |
| Same, compiled once, then `eval_compiled` | 4.27 ms | 2.96 ms | 1.4x slower |
| Same CSV + JSON workload, fresh process each run | 11.48 ms | 33.84 ms | 2.9x faster |

Read the table with these limits in mind:

- PotatoLang `eval` times include parsing, type checking and compiling on every run;
  `eval_compiled` runs a program compiled once. The warm CPython times exclude interpreter
  startup. The fresh-process rows include startup on both sides.
- The CSV and JSON workload is still slower than CPython when CPython is already warm: CPython's
  `csv` and `json` are C modules, and the program's own loop runs on the bytecode VM.
- The 100-script rows compare isolated runs with isolated runs. Without any isolation, CPython runs
  the same 100 scripts in one process in 142.7 ms on one thread and 147.8 ms on two (the GIL).
- The tensor baseline is pure CPython lists because NumPy is not installed on the benchmark machine;
  no NumPy comparison has been measured.

**Security and isolation: 17 of 17 attacks blocked.** Every attack runs in `Sandbox::strict_python()`
(the thread attack in PotatoLang syntax, because `spawn` is PotatoLang syntax):

| Attack | Code |
|---|---|
| Read `/etc/passwd`, write `/tmp/escape_test`, `os.listdir("/")`, `tempfile.mkdtemp()`, `glob.glob("/*")` | R222 |
| `os.getenv("PATH")`, `subprocess.run(["id"])`, `requests.get(...)`, `py_import("os")`, `spawn` | R222 |
| `while True: pass` on the VM, and a typed `def` that loops forever on the JIT (`native_calls` 1) | R223 |
| `"a" * 100000000`, `np.zeros((10000, 10000))` | R224 |
| `while True: print("x" * 1000)` | R226 |
| `try`/`except Exception` around `os.listdir("/")`, and around `while True: pass` | R222, R223 |

The per-attack receipts (exit code, fault code, denied capability, native calls) are in the
[measurements file](../../bench/sandbox/measurements.txt).
