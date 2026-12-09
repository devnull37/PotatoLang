# Evaluating PotatoLang

PotatoLang (ptl) Yukon is a Python-shaped language with `let`/`var` declarations,
`end`-closed blocks, whole-program type inference, value semantics, built-in tensors,
and tools that return structured diagnostics. The default runner uses a bytecode VM with
a tiered Cranelift JIT for eligible typed functions; `potato bake --to exe` emits C and
links an optimizing GCC executable. See the [language spec](../../SPEC.md) and
[performance guide](performance.md).

## When ptl fits

| Choose ptl when… | Prefer another language when… |
|---|---|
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
| Language, checker, formatter, tests, packages/lockfile, LSP, and opt-in MCP | Implemented; see the current [CLI spec](../../spec/tools.md) and [built-ins](../../spec/builtins.md). | These describe available commands and package behavior; they are not adoption measurements. |
| VM/JIT plain-code speed | Measured, workload-dependent. P6 records best/best speedups of fib **14.86x**, loops **21.58x**, strings **7.15x**, and lists **8.28x**. The 20x language-wide target remains unmet. | [P6 measurements](../../potato_lang/tests/yukon_p6/measurements.txt) |
| Agent first-try pass rate | Below the stated **90%** gate in the reported full-spec arm: Sonnet 5.5 measured **80.0%** and GPT-6.1-Sol **70.0%**. The evaluation marks the gate failed and its model/arm coverage incomplete; it used a frozen evaluation binary. | [Held-out agent evaluation](../research/bench-yukon.md); the [release gate](../DESIGN-YUKON.md) specifies the threshold and originally names GPT-6 Luna. |
| Cross-tier correctness | The P8 report records **678/678** matching corpus programs across interpreter, VM, JIT, and native output. P5 records **1,000,000** differential fuzz programs with **0** divergences. | [P8 measurements](../../potato_lang/tests/yukon_p8/measurements.txt); [P5 measurements](../../potato_lang/tests/yukon_p5/measurements.txt) |
| Native performance versus C and Rust | Measured on a shared VPS; most listed long tasks miss the stated per-task goal. The current table is in [Performance](performance.md). | [P8 measurements](../../potato_lang/tests/yukon_p8/measurements.txt). P8c re-measurement is in progress. |
| C FFI | Implemented with limits: Linux x86-64 SysV, scalar/string/pointer types, and at most 32 arguments; no callbacks or by-value structs/unions. Raw foreign pointer lifetimes remain with the C library; ptl-owned buffers require explicit release. | [W-FFI design](../DESIGN-YUKON.md); [FFI built-ins](../../spec/builtins.md#ffi). |
| Memory-safety evidence | Missing. The owner has deferred formal memory-safety work. Value semantics and checked operations are language behavior, not an external safety case; FFI does not check arbitrary native pointer use. | [Enterprise adoption research](../research/enterprise-adoption.md); [W-FFI design](../DESIGN-YUKON.md). |
| Ecosystem and platform coverage | Small ecosystem: no registry, semver ranges, signing, SBOM, or dependency audit. No published cross-target matrix; AOT targets the baking machine, and FFI is limited to Linux x86-64 SysV. | [Package design](../DESIGN-YUKON.md); [AOT notes](../../potato_lang/src/backends/C-AOT.md); [FFI design](../DESIGN-YUKON.md). |

The tagline's **20x** Python target is not established by these measurements. The enterprise-adoption
research note predates the implemented package manager and LSP and the W-FFI implementation; its
rows describing those as absent are stale against the current [tool spec](../../spec/tools.md),
[built-ins](../../spec/builtins.md#ffi), and [design](../DESIGN-YUKON.md). Its ecosystem,
safety-evidence, and support concerns still apply.
