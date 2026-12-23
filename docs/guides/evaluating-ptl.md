# Evaluating PotatoLang

PotatoLang has two faces. The first is a deny-by-default Rust sandbox that runs standard Python 3
syntax (or ptl) with fuel, memory, time and output budgets, for AI Code Mode, data and tensor scripts,
and evaluation harnesses: `potato sandbox`, `potato code-mode` and the embeddable `Sandbox` type
([Sandbox and Code Mode](sandbox.md)). The second is the language itself.

PotatoLang (ptl) Yukon is a Python-shaped language with `let`/`var` declarations,
`end`-closed blocks, whole-program type inference, value semantics, built-in tensors,
and tools that return structured diagnostics. The default runner uses a bytecode VM with
a tiered Cranelift JIT for eligible typed functions; `potato bake --to exe` emits C and
links an optimizing GCC executable. See the [language spec](../../SPEC.md) and
[performance guide](performance.md).

## When ptl fits

| Choose ptl when… | Prefer another language when… |
|---|---|
| You run code an agent wrote and want it deny-by-default, budgeted, fast to start and in-process, in plain Python 3 with a built-in standard library. | The code needs `pip` packages, real threads or C extensions, or you need an operating-system isolation boundary rather than a language sandbox. |
| Agent-authored application logic benefits from explicit declarations, checked types, a short spec, and a check/fix/test loop. | Your program depends on libraries or integrations that ptl does not provide. Its package manager accepts git and path dependencies, but there is no package registry. |
| You want to move between Python-shaped code and typed native kernels in one source tree, and have measured your own hot paths. | A portable C ABI, callbacks, by-value C aggregates, or calling ptl from Python is a requirement. The current C FFI is limited to Linux x86-64 SysV; Python cannot call back into ptl. |
| You can deploy a binary built for the target machine and accept VM fallback for unsupported constructs. | You need a supported cross-compilation or platform matrix. AOT uses `-march=native` and the repository does not publish cross-target coverage. |
| Your team can evaluate a young language and its current support model. | You need an externally reviewed memory-safety case, a mature language ecosystem, or a vendor/support commitment as a procurement requirement. |

| Existing choice | Consider ptl for… | Keep the existing choice for… |
|---|---|---|
| C | Agent-written logic where values, runtime checks, the VM/JIT, and source-level tooling reduce manual implementation work. | Existing C ABI integration, direct platform APIs, or kernels where the measured C result is a requirement. |
| Rust | Application code where Python-like expressions and agent diagnostics matter more than Rust-specific guarantees and libraries. | Projects whose safety case depends on Rust's safe-code model, or that need Rust crates and direct native integration. |
| Python | Typed code or a compiled path where the needed Python packages can be reached through the VM interop bridge. | Work that relies on Python's wider ecosystem, dynamic object model, or Python calling back into the program. |
| Go | Agent-authored logic where ptl's language surface and built-ins suit the project. | Projects already standardized on Go's deployment, service, and package ecosystem. |
| Zig | High-level agent-authored code that does not need Zig's lower-level control. | Projects that need explicit memory/layout control or Zig's target/build workflow. |

These are screening criteria, not a claim that ptl wins each comparison. Benchmark the application's
workloads and include integration, deployment, and review costs in the decision.

## Evidence and gaps

| Area | Status | Evidence |
|---|---|---|
| Sandbox and Code Mode | Implemented: `potato sandbox`, `potato code-mode` (MCP), `potato check --dialect py`, the Rust `Sandbox` API, the Python package `potatolang_sandbox`, the Node.js package `@potatolang/sandbox` and the C library `ptl_sandbox_c`, with full Python 3.13 (a dynamic engine behind the typed one, and more than 110 standard library modules), receipts, suspend and resume at tool calls, stateful transactional workspaces with copy-on-write snapshots and forks, and a browser playground with Python Sandbox and Classic PotatoLang modes. Not externally reviewed; it is a language sandbox, not an operating-system boundary. | [Sandbox guide](sandbox.md); tests in `potato_lang/tests/sandbox.rs`, `py_dialect.rs` and `code_mode.rs`, `bindings/python/tests` and `bindings/node/test.mjs`. |
| Sandbox security matrix | **29 of 29** escape and exhaustion attacks blocked with the expected code: host files, directory listing, environment, subprocess, network, tempfile, glob, Python bridge, `ctypes`, threads and channels (`R222`), VM and JIT infinite loops (`R223`), string and tensor memory bombs (`R224`), shared-structure bombs in `==`, `repr` and `json.dumps` (`R223`, `R224`), output flood (`R226`), `try`/`except` around a denied call and around an infinite loop, and `with open()` on host paths and on a read-only virtual file (`R222`), a plot memory bomb and an `itertools.permutations` explosion inside one builtin call (`R224`), and a backslash URL that HTTP clients could read as a host outside the allow-list (`R222`), and a list read out of bounds after a JIT loop (`R205`). | [Sandbox measurements](../../bench/sandbox/measurements.txt) |
| Sandbox speed | Measured medians against CPython 3.13.5 on a shared VPS: in-process eval of a small expression **3.2 us** with parse and compile (**0.66 us** for a program compiled once, **0.48 us** for its value on a reusable `SandboxRunner` with `run_value`); from Python through `potatolang_sandbox`, **10.0 us**, **5.1 us** compiled and **2.8 us** for the value only (`eval_compiled_value`); workspace snapshot and fork **0.04 us** each in Rust (**2.19 us** and **1.58 us** from Python) with a 100,000-element list, a 10,000-entry dict and a 256x256 tensor; fresh process **4.88 ms** vs **17.52 ms**; 100 scripts on 2 threads **23.7x** faster than 2 CPython worker processes (**304x**, 29,326 scripts/s, from one shared compiled program); typed numeric loop on the JIT **91.4x** (**103x** compiled once); 64x64 tensor scoring **22.0x** (against pure CPython lists, as NumPy was not installed). Programs that need the full Python engine, against warm CPython: a simulation with many objects **1.36x faster**, a CSV and JSON aggregation **1.09x faster**, a short class workload **1.28x slower**, a text workload **2.0x slower**; with a fresh process for each run all four are faster (**1.5x**, **3.2x**, **2.1x** and **1.2x**). | [Sandbox measurements](../../bench/sandbox/measurements.txt) |
| Language, checker, formatter, tests, packages/lockfile, LSP, and opt-in MCP | Implemented; see the current [CLI spec](../../spec/tools.md) and [built-ins](../../spec/builtins.md). | These describe available commands and package behavior; they are not adoption measurements. |
| VM/JIT plain-code speed | Measured, workload-dependent. Best/best speedups over CPython: fib **14.86x**, loops **21.58x**, strings **7.15x**, and lists **8.28x**. The language-wide plain-code speed target remains open. | [VM/JIT measurements](../../potato_lang/tests/yukon_p6/measurements.txt) |
| Agent first-try pass rate | Below the stated **90%** gate in the full-spec arm: Sonnet 5.5 measured **80.0%** and GPT-6.1 Sol **70.0%** (Python: 100.0% and 98.9%). The evaluation marks the gate failed and its model coverage incomplete; it used a frozen older binary. | [Held-out agent evaluation](../research/bench-yukon.md); the [release gate](../DESIGN-YUKON.md) specifies the threshold. |
| Cross-tier correctness | **678/678** matching corpus programs across interpreter, VM, JIT, and native output; **1,000,000** differential fuzz programs with **0** divergences. | [Native compiler measurements](../../potato_lang/tests/yukon_p8/measurements.txt); [JIT fuzz measurements](../../potato_lang/tests/yukon_p5/measurements.txt) |
| Native performance versus C and Rust | Measured on a shared VPS; most listed long tasks miss the stated per-task goal. The current table is in [Performance](performance.md). A re-measurement is in progress. | [Native compiler measurements](../../potato_lang/tests/yukon_p8/measurements.txt) |
| C FFI | Implemented with limits: Linux x86-64 SysV, scalar/string/pointer types, and at most 32 arguments; no callbacks or by-value structs/unions. Raw foreign pointer lifetimes remain with the C library; ptl-owned buffers require explicit release. FFI is a denied capability inside the sandbox. | [Design notes](../DESIGN-YUKON.md); [FFI built-ins](../../spec/builtins.md#ffi). |
| Memory-safety evidence | Missing. The owner has deferred formal memory-safety work. Value semantics and checked operations are language behavior, not an external safety case; FFI does not check arbitrary native pointer use. | [Enterprise adoption research](../research/enterprise-adoption.md); [design notes](../DESIGN-YUKON.md). |
| Ecosystem and platform coverage | Small ecosystem: no registry, semver ranges, signing, SBOM, or dependency audit. No published cross-target matrix; AOT targets the baking machine, and FFI is limited to Linux x86-64 SysV. | [Design notes](../DESIGN-YUKON.md); [AOT notes](../../potato_lang/src/backends/C-AOT.md). |

No measurement in this repository shows ptl as 20x faster than Python across programs; the numbers
above are per workload. The enterprise-adoption research note predates the package manager, the LSP,
the C FFI and the sandbox; its rows describing those as absent are stale against the current
[tool spec](../../spec/tools.md), [built-ins](../../spec/builtins.md#ffi), and [design](../DESIGN-YUKON.md).
Its ecosystem, safety-evidence, and support concerns still apply.
