```
      .-~~~~~~-.          ___     _        _       _
    .'  o    .  '.       | _ \___| |_ __ _| |_ ___| |   __ _ _ _  __ _
   /  .   ___  o  \      |  _/ _ \  _/ _` |  _/ _ \ |__/ _` | ' \/ _` |
  |  o   (o o)   . |     |_| \___/\__\__,_|\__\___/____\__,_|_||_\__, |
  |      \___/  o  |                                             |___/
   \  .        .  /
    '.  o   .   .'       PotatoLang 2.0.0 "Yukon"
      '-.......-'        the one built for agents
```

**A sub-millisecond, deny-by-default Rust sandbox for AI Code Mode, fast data and tensor scripts,
and evaluation harnesses.** Write plain Python 3 (`--dialect py`, the default for `potato sandbox`)
or classic PotatoLang (`.ptl`). There is no CPython inside, no containers and no `pip install`.

- **Real Python.** Classes, inheritance, generators, `async`, `match`, exceptions, big integers and
  more than 110 standard library modules work as in CPython 3.13. Programs that an analysis proves
  equal run on a typed bytecode VM with a fuel-metered JIT; everything else runs on a complete
  dynamic engine with its own JIT in the same sandbox ([what differs](docs/guides/sandbox.md#python-support)).
- **Fast to start.** A strict in-process sandbox eval of a small expression takes a median of 3.2 us
  with parse and compile, and 0.66 us for a program compiled once with `Sandbox::compile`
  (`SandboxRunner::run_value`: 0.48 us); a fresh `potato sandbox` process takes 4.88 ms against
  17.52 ms for `python3`. From Python, the `potatolang_sandbox` package runs a compiled program in
  5.1 us (2.8 us for the value only with `eval_compiled_value`) on a cached native `PtlRunner`.
- **Fast to run.** Typed loops run about 91 times faster than CPython on the JIT. Programs that need the
  full engine get machine code too when they run long enough: a shop simulation with many objects is
  1.36 times faster than warm CPython. Short programs with many objects and programs with much text
  are still slower there, 1.28 and 2.0 times in our measurements
  ([sandbox measurements](bench/sandbox/measurements.txt)).
- **Stateful and transactional.** A workspace keeps variables, functions, classes, imports and
  virtual files from one turn to the next, and a failed turn changes nothing. Copy-on-write
  snapshots and forks take 0.04 us each in Rust and about 2 us from Python, on a workspace that
  holds a 100,000-element list, a 10,000-entry dict and a 256x256 tensor
  ([sandbox measurements](bench/sandbox/measurements.txt)).
- **Deny by default.** Files, network, environment, subprocesses, threads, native code and the Python
  bridge are off. Fuel, memory, wall-time and output budgets stop runaway code, and `try`/`except` cannot
  catch those faults. 29 of 29 escape and exhaustion attacks are blocked in the
  [security matrix](bench/sandbox/measurements.txt).
- **Tests that look for the bug.** `potato verify` reads plain Python, makes inputs from the annotations
  and shows the smallest one that breaks a rule. It runs `async` tests with the tasks in other orders,
  checks every state of a small model and that the real code does the same, and `--mutants` lists the
  changes to your code that no test notices ([how it works](skills/ptl/references/verify.md)).
- **Proofs where they are possible.** After the random cases it looks for a proof for every input, of any
  size. It knows whole numbers, conditions, loops with an invariant and short lists, and says why when it
  finds none. The proof is about the Python code, not about the machine below it.
- **What code can touch, before it runs.** `potato effects` lists files, network, environment and more for
  each function; `@needs('files')` sets a limit. The sandbox still enforces its own limits.
- **Batteries included.** `json`, `csv`, `re`, `datetime`, `collections`, `dataclasses`, `decimal`,
  `pathlib`, `unittest`, NumPy arrays and many more modules are built in.
- **Receipts.** Every run returns a `ptl.receipt/1` JSON receipt with the result, output, error position,
  fuel, peak memory, denied capabilities and SHA-256 hashes of the source and every tool call.

Every number in this README links to the measurements file it comes from.

## A 20-second Code Mode example

```sh
potato sandbox -e 'import numpy as np
w = np.array([0.5, 0.25])
scores = np.ones((3, 2)) @ w
float(np.sum(scores))' --receipt
# {"schema":"ptl.receipt/1","ok":true,"exit_code":0,"result":2.25,...}

potato sandbox -e 'import os
os.listdir("/")'
# <eval>:2:1: R222 capability denied: os.listdir / needs filesystem      (exit code 1)

potato code-mode --tools-manifest examples/code_mode_tools.json   # stdio MCP server: run_code, check_code, sandbox_info
```

`potato code-mode` gives an agent three small tools instead of one tool per host operation. The agent
writes one short program, does its loops and joins inside the sandbox, and calls the host operations you
expose as `tools.NAME(...)`. Rust hosts embed the same sandbox with `Sandbox::strict_python()`, including
sessions that suspend at a tool call and resume when the host answers. The
[sandbox guide](docs/guides/sandbox.md) covers setup for Claude Code, Codex and OpenCode, embedding,
the security model and what differs from CPython.

Python, Node.js and C hosts use zero-dependency packages:

```python
from potatolang_sandbox import Sandbox          # bindings/python, in process through libptl_sandbox_c

sb = Sandbox.strict_python().with_read_only_file("sales.csv", "region,qty\nnorth,3\nsouth,5\n")
r = sb.eval("import csv\nwith open('sales.csv') as f:\n    rows = list(csv.DictReader(f))\nsum(int(r['qty']) for r in rows)")
print(r.ok, r.result)                           # True 8
```

```js
import { Sandbox } from "@potatolang/sandbox";   // bindings/node, one persistent potato code-mode worker
const sb = await Sandbox.strictPython({ toolsManifest: "examples/code_mode_tools.json" });
console.log((await sb.eval("sum(x * x for x in range(10))")).result);   // 285
await sb.close();
```

```c
#include "ptl_sandbox.h"                         /* ptl_sandbox_c: the C ABI, JSON in and out */
char *r = ptl_sandbox_eval_json("{\"code\": \"sum(x * x for x in range(10))\"}");
puts(r);                                         /* {"schema":"ptl.receipt/1","ok":true,...,"result":285,...} */
ptl_sandbox_free_string(r);
```

See [`bindings/python`](bindings/python), [`bindings/node`](bindings/node) and
[`ptl_sandbox_c`](ptl_sandbox_c) for build steps.

## Guides

- [Sandbox and Code Mode](docs/guides/sandbox.md)
- [Evaluate ptl](docs/guides/evaluating-ptl.md)
- [From Python](docs/guides/from-python.md)
- [Performance](docs/guides/performance.md)
- [Coding agents](docs/guides/agents.md)
- [Tests with made inputs: `potato verify`](skills/ptl/references/verify.md)
- [PotatoLang, Blood and Rattle](docs/guides/compare.md)
- [Team adoption](docs/guides/team-adoption.md)

## Set up with your agent

Paste this into your coding agent:

```text
Set up PotatoLang from https://github.com/devnull37/PotatoLang and read its skill in
skills/ptl/SKILL.md. From now on, run and test Python that you write with it.
```

`potato guide` prints the same skill offline, and `potato guide --install ~/.claude/skills` (or the
skills folder of another agent) writes it as files.

## Install and build

On Linux or macOS, install the latest release without Rust or `sudo`:

```sh
curl -fsSL https://raw.githubusercontent.com/devnull37/PotatoLang/main/scripts/install.sh | sh
potato sandbox -e 'print("hello from the sandbox")'
potato new demo && cd demo           # main.ptl, a test and AGENTS.md
potato run main.ptl
potato spec                          # the whole language on one page
```

For a pinned version, set `PTL_VERSION=v2.0.0` before `sh` in the install command. See [install details](docs/install.md) for checksums, offline installs, upgrades and source builds. `potato bake --to exe` also needs GCC on Linux.

Or try the [playground](https://devnull37.github.io/PotatoLang/playground.html) in your browser (WebAssembly). Its
**Python Sandbox** mode runs Python 3 in the deny-by-default sandbox and shows the receipt of every
run; **Classic PotatoLang** mode runs `.ptl` programs.

## The classic PotatoLang tour

PotatoLang (ptl) is also a language of its own: Python 3 with three changes that make it safe for
agents. Every block closes with `end`, names are made with `let` (never changes) or `var` (can change),
and values copy instead of sharing. Types are optional; typed code gets native speed. Tensors and
autodiff are built in. The whole language is one page: [SPEC.md](SPEC.md), or `potato spec`.

```ptl
type Spud(name: str, grams: int)

fn total(bag: list[Spud]) -> int
    var sum = 0
    for s in bag
        sum += s.grams
    end
    return sum
end

let bag = [Spud("Russet", 200), Spud("Yukon Gold", 150)]
print(f"{len(bag)} spuds, {total(bag)} g")        # 2 spuds, 350 g

var w = randn(3, 1)                                # tensors and autodiff are built in
let x = randn(8, 3)
let y = x @ tensor([[1.0], [2.0], [3.0]])
fn loss(w: tensor) -> float
    return mean((x @ w - y) ** 2)
end
for _ in range(100)
    w -= 0.1 * grad(loss)(w)
end

test "total adds grams"
    assert total(bag) == 350
end
draw potato
```

`potato run tour.ptl` runs it, `potato test tour.ptl` runs the `test` blocks, `potato fmt` prints the one
canonical form. If you write `x = 1` instead of `let x = 1`, you get this, not a surprise at run time:

```text
main.ptl:12:5-10 E107 `total` is a let, it cannot change; fix(machine) 11:5-8 => var
```

## Measured speed

All numbers were measured on a shared VPS under load, against CPython 3.13.5 unless a row says
otherwise. They vary with load; the raw samples are in the files linked.

**Sandbox against CPython** ([bench/sandbox/measurements.txt](bench/sandbox/measurements.txt), medians,
every process at `nice -n 19`; reproduce with `python3 bench/sandbox/run.py`):

| Workload | PotatoLang sandbox | CPython | Ratio |
|---|---|---|---|
| In-process eval of `1 + 2 * 3`, a new source text each time (Rust `Sandbox::eval`) | 3.2 us | (no in-process sandbox) | |
| Same, compiled once, then `eval_compiled` (Rust) | 0.66 us | (no in-process sandbox) | |
| Same on a reusable `SandboxRunner`: `run` / `run_value` (value only) | 0.74 us / 0.48 us | (no in-process sandbox) | |
| Same from Python (`potatolang_sandbox`): `eval` / `eval_compiled` / `eval_compiled_value` | 10.0 us / 5.1 us / 2.8 us | (no in-process sandbox) | |
| Workspace snapshot / fork (100,000-element list, 10,000-entry dict, 256x256 tensor), Rust | 0.04 us / 0.04 us | (no in-process sandbox) | |
| Same workspace snapshot / fork from Python | 2.19 us / 1.58 us | (no in-process sandbox) | |
| Fresh process, print one expression | 4.88 ms | 17.52 ms | 3.6x faster |
| 100 small scripts on 2 threads (each parsed and compiled) vs 2 worker processes | 43.8 ms | 1038.3 ms | 23.7x faster |
| The same 100 scripts from one shared compiled program (29,326 scripts/s) | 3.41 ms | 1038.3 ms | 304x faster |
| Typed numeric loop on the JIT, fuel metered, warm | 2.05 ms | 187.26 ms | 91.4x faster |
| The same loop compiled once, then `eval_compiled` | 1.82 ms | 187.26 ms | 103x faster |
| 64x64 matmul + normalize + mean, warm (CPython uses lists; NumPy was not installed) | 0.88 ms | 19.26 ms | 22.0x faster |
| The same tensor workload compiled once, then `eval_compiled` | 0.83 ms | 19.26 ms | 23.2x faster |
| The same tensor workload compiled once, run from Python | 1.02 ms | 20.17 ms | 19.9x faster |
| CSV + JSON filter and aggregate, 1,000 rows each, compiled once, then `eval_compiled` | 2.90 ms | 3.30 ms | 1.14x faster |
| The same CSV + JSON workload, warm, with parse and compile on every run | 3.02 ms | 3.30 ms | 1.09x faster |
| The same CSV + JSON workload, fresh process each run | 12.37 ms | 39.82 ms | 3.2x faster |
| Classes: dataclasses, enums, inheritance, properties, 500 objects, warm | 10.70 ms | 8.39 ms | 1.28x slower |
| The same class workload, fresh process each run | 21.86 ms | 46.45 ms | 2.1x faster |
| Text: regular expressions, formats and dates over log lines, warm | 23.20 ms | 11.62 ms | 2.0x slower |
| The same text workload, fresh process each run | 36.78 ms | 43.40 ms | 1.2x faster |
| Shop simulation: 30,000 orders with classes, `super()`, generators, dicts and a heap, warm | 165.01 ms | 224.89 ms | 1.36x faster |
| The same simulation, fresh process each run | 159.71 ms | 246.51 ms | 1.5x faster |

Sandbox times include parsing, checking and compiling on every run, except the compiled-program
rows. The typed loop and the 100 scripts run on the typed engine; the other workloads need the full
Python engine. That engine compiles a hot loop or function only after the program has done enough work
to pay for it, so the simulation gains from machine code and the short class workload does not. The text
workload is slower because `re` and `datetime` are C modules in CPython. The
snapshot and fork rows time one call each; the values are shared, and the first write on either
side copies only what it changes. The security matrix in the same
[measurements file](bench/sandbox/measurements.txt) blocks 29 of 29 escape and exhaustion attacks, including memory, combinatorial and exponential DAG bombs,
JIT post-loop bounds checks, and a URL that HTTP clients could read as a host outside the allow-list.

**VM and JIT against CPython** (whole-process best time over best time, startup and compilation included;
`bench/perf` from the [VM/JIT measurements](potato_lang/tests/yukon_p5/measurements.txt), `bench/speed` from the
final table of the [later VM/JIT measurements](potato_lang/tests/yukon_p6/measurements.txt)):

| Workload | Speedup vs CPython |
|---|---|
| `bench/perf` fib | 15.74x |
| `bench/perf` loop3m | 27.45x |
| `bench/speed` fib | 14.86x |
| `bench/speed` loops | 21.58x |
| `bench/speed` strings | 7.15x |
| `bench/speed` lists | 8.28x |

Plain code is 7x to 27x faster on these workloads, not on every program. The
[later VM/JIT measurements](potato_lang/tests/yukon_p6/measurements.txt) say the plain-code speed target is
still open.

**ML against PyTorch CPU** ([ML measurements](potato_lang/tests/yukon_m6/measurements-2.txt), two
threads each, same initial weights and data, best / median):

| Task | ptl | PyTorch 2.8.0 CPU | ptl / PyTorch (best) |
|---|---|---|---|
| MNIST epoch (784-128-10, Adam, batch 64), seconds | 1.357 / 1.752 | 2.235 / 2.907 | 0.607x |
| linear regression, ms | 3.743 / 4.440 | 33.407 / 42.962 | 0.112x |
| MLP, ms | 5.395 / 8.039 | 79.281 / 105.884 | 0.068x |
| CNN, ms | 6.821 / 8.149 | 68.401 / 84.430 | 0.100x |
| char bigram, ms | 3.558 / 4.051 | 51.282 / 69.259 | 0.069x |
| k-means, ms | 0.525 / 0.649 | 3.888 / 5.466 | 0.135x |

The small examples include a narrower PyTorch scope (training and evaluation only), as the file
explains, so read those ratios as "comfortably faster", not as exact factors.

**Native code** (`potato bake --to exe`, C through gcc): the [native compiler measurements](potato_lang/tests/yukon_p8/measurements.txt)
put ptl at or below both C and Rust on 1 of 8 long tasks, so the goal of matching C and Rust is not met.
The [performance guide](docs/guides/performance.md) has the full table.

**Agent first-try pass rate**: in the [held-out agent evaluation](docs/research/bench-yukon.md) (30 held-out
tasks with 3 samples each, the full spec in the prompt, a frozen older binary), Sonnet 5.5 wrote passing ptl on the first try 80.0% of the
time and GPT-6.1 Sol 70.0%, against 100.0% and 98.9% for the same tasks in Python. That is below the 90%
release gate, and the evaluation marks the gate as failed.

## Built for agents

```sh
potato check f.ptl --json     # one JSON document: code, span, message, hint, fix
potato fix f.ptl              # apply the sure ("machine") fixes, re-check, repeat (at most 5 passes)
potato test f.ptl --json      # NDJSON test events
potato explain E107           # what a code means, with a wrong and a right example
potato profile f.ptl --json   # ranked hot spots with performance notes and a suggested fix
potato outline f.ptl          # symbols with guarded-edit hashes (see also `potato show`, `potato edit`)
```

- **Code Mode.** `potato code-mode` is a stdio MCP server whose three tools run, check and describe sandboxed
  Python 3 or ptl programs. `potato sandbox` runs one program from the shell; `potato check agent.py --json`
  checks Python with Python line numbers. See the [sandbox guide](docs/guides/sandbox.md).
- **MCP is opt-in.** `potato mcp` is a stdio MCP server (spec, check, fix, fmt, run, test, outline, show, edit,
  profile, repl). Nothing starts it for you and nothing switches an agent to ptl: the developer adds it to their
  agent's config on purpose.
- **LSP.** `potato lsp` gives diagnostics with quick-fix actions, hover, go to definition, symbols, formatting and
  completion. The [VS Code extension](editors/vscode/) uses it.
- **Docs for models.** `potato docs --llms` and `--llms-full`; [llms.txt](llms.txt); `potato new` writes an `AGENTS.md`.
- The loop an agent follows: `check --json`, `fix`, `test --json`, `run`.

## Batteries, no installs

`json`, `csv`, files, `os`/`path`/`glob`, `re`, `datetime`, `requests`, `subprocess`, `random`, `time` and a few
`plot` helpers are built in, with tensors and autodiff (`grad`, `adam`, `batches`, `conv2d`). `potato spec --section builtins`
lists them. Examples in [examples/](examples/) and [examples/ml/](examples/ml/). Inside `potato sandbox` and
`potato code-mode`, files are virtual and `requests`, `subprocess`, `os` and the environment are denied unless the
policy grants them.

## Python interop

```ptl
import py "numpy" as np
let a = np.arange(6)
print(a.sum())
```

Python modules load on first use (set `PTL_PYTHON_LIB` or `VIRTUAL_ENV` if needed). Plain values cross by value,
NumPy arrays become tensors, other objects stay handles. This runs on the VM tier (the JIT and native code call it
through the VM), and Python cannot call back into ptl yet. Errors have codes P900 to P903.

## Packages and editions

```sh
potato add <git-url|path>[@rev]    # pins the full commit and installs
potato install --locked            # verifies every sha256 in potato.lock
```

`potato.lock` pins a sha256 of each package tree; nothing runs at install (no build scripts). There is no registry yet.
Set `edition = "2026"` in `potato.toml` (or `# edition: 2026` atop a file): code of a supported edition keeps building,
and a breaking change ships only in a new edition.

## Threads

```ptl
fn square(n: int) -> int
    return n * n
end

let h = spawn square(7)
print(h.join())                       # 49
print(par_map(square, [1, 2, 3, 4]))  # [1, 4, 9, 16], in input order
let tx, rx = chan()
```

Threads are isolated: values are moved or copied across, never shared, so there are no data races.
They run on the VM and JIT tiers; `PTL_THREADS=n` caps how many run at once. Not yet: select over channels,
deadlock detection and shared state.

## Easter eggs

Spud lives. `draw potato` draws him, `spud()` and `potato_fact()` talk, `potato fact` tells a true fact, and the
errors keep their friendly voice (`--pretty`). Try `potato` with no arguments for the menu, and
`potato race examples/fibonacci.ptl` to watch the backends race.

## Coming from 1.0 "Russet"

2.0 is a breaking release. `potato migrate old.ptl -o new.ptl` rewrites 1.0 code. The 1.0 words (`say`,
`otherwise`, `give back`, `count i from`) are gone. The Rust, JavaScript, Python and hand-written x86-64
assembly bakers from 1.0 are still in `potato bake`; `legacy/` keeps the original Windows transpiler builds.
See [CHANGELOG.md](CHANGELOG.md).

## Hacking on PotatoLang

```
potato_lang/          the Rust crate: parser, checker, VM, JIT glue, CLI, bakers (src/backends/)
ptl_rt/ ptl_vm/       runtime values and the register VM
ptl_jit/              the Cranelift JIT and code cache
ptl_py/               the full Python 3.13 engine and its standard library (no unsafe code)
ptl_pyjit/            machine code for that engine: a small unsafe layer over Cranelift
ptl_tensor/           tensor kernels and autodiff
bench/                sandbox, perf, speed, native and agents suites
examples/             example programs with .out golden output
SPEC.md               the language on one page          docs/DESIGN-YUKON.md   the design notes
editors/vscode/       VS Code extension                 launch-video/          the launch video, made with code
```

```sh
cd potato_lang
cargo test --release -- --test-threads=2
```

## License

Apache 2.0. See [LICENSE](LICENSE).
