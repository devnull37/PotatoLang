# Performance model

ptl has a reference interpreter, a register bytecode VM, a tiered Cranelift JIT, and an AOT path that
emits C and invokes GCC. A program can use more than one path: inferred typed functions may run as
native code while dynamic or unsupported operations remain on the VM.

## Which engine runs what

| Command / code | Execution path |
|---|---|
| `potato run file.ptl` | Default VM with lazy JIT compilation for eligible typed functions. |
| `potato run file.ptl --tree` | Tree-walking reference interpreter. Use it for semantic comparison. |
| Untyped or unsupported functions, Python interop, tracked autodiff values, and dynamic boundaries | VM path. Whole-program inference still checks unannotated code; `Any` or unsupported signatures can prevent native lowering. |
| `potato bake file.ptl --to exe` | Checked ptl is lowered to C, compiled with GCC at `-O3`, and linked with the static ptl runtime. Unsupported entries can remain bytecode-backed. The executable is tuned for the baking machine's CPU. |

Concrete inferred types let the JIT/AOT keep scalar numbers unboxed, use inline record/tuple values,
and lower eligible lists and loops to native operations. An annotation does not force a function onto
the native path if its signature or operations are unsupported. The JIT compiles a reached function
at the first native entry and recompiles it for speed after **1,000** calls or **10,000** loop
back-edges; these thresholds and the VM fallbacks are described in the
[P5 measurements](../../potato_lang/tests/yukon_p5/measurements.txt). Use
`potato check file.ptl --types` to inspect inference, and use the runtime profile to inspect the path
actually exercised.

## Inspecting the output

`potato bake file.ptl --to c --stdout` prints the generated C. Read it to see which code became direct
scalar operations, inline values, and loops, and where code calls runtime helpers or dispatches to
the VM. The generated C uses the matching static runtime; it is not a standalone C translation of
every library operation. `--to exe` runs the optimizing C build and link step. See the [AOT notes](../../potato_lang/src/backends/C-AOT.md).

`potato profile file.ptl --tier jit --json` reports the observed run as JSON. The `hot` entries rank
functions by self and inclusive time; `hot_lines` points to source lines; `calls` gives observed call
counts; `alloc` attributes requested allocation bytes; `kernels` reports tensor kernels; `notes`
contains P8xx explanations. Allocation-request bytes are not live memory, and profiled timings include
instrumentation. The [M6 profile report](../../potato_lang/tests/yukon_m6/measurements-2.txt)
states that requested bytes are not live memory and that profiling adds instrumentation. Read the
profile as a diagnosis of that run, not as a benchmark result.

P8xx notes identify common costs:

| Note | Meaning |
|---|---|
| P800 | A hot function is boxed because a type is `Any`. |
| P801 | A write copied a shared large value. |
| P802 | A tensor operation stops fusion. |
| P803 | A list grows one item at a time in a hot loop. |
| P804 | A dynamic-to-typed check repeats in a hot loop. |
| P805 | A non-contiguous tensor view was copied for a kernel. |

## Costs the compiler preserves

- **Checked arithmetic:** integer overflow and invalid division remain faults. Checked operations and
  strict scalar float behavior still cost work in hot loops; P6 identifies checked numeric loop work
  as an open optimization area.
- **Copy-on-write:** assigning a value shares storage until a write. Unique values can be updated in
  place; a write to shared storage must preserve the old copy. Retained aliases, snapshots, and list
  headers can make mutation expensive.
- **Finite checks:** scalar math faults when finite operands create a non-finite result; tensor checks
  remain enabled. AOT uses deferred flags where it can preserve the same fault behavior, but those
  checks do not make the benchmark kernels vectorized.
- **Dynamic calls and imports:** values crossing to VM or host helpers add conversion and dispatch
  work. AOT/JIT coverage does not imply that each operation is native.

## Current measurements

P6's AFTER `bench/speed` table reports best/best speedups versus CPython of fib **14.86x**, loops
**21.58x**, strings **7.15x**, and lists **8.28x**. The 20x claim is not met across that suite.
[P6 measurements](../../potato_lang/tests/yukon_p6/measurements.txt).

The following is the current native table copied from the README. Values are median whole-process
milliseconds for the long task sizes; ratios are ptl divided by the named native peer. The P8 report
states the per-task goal is not met on most rows. **P8c re-measurement in progress.**
[P8 measurements](../../potato_lang/tests/yukon_p8/measurements.txt).

| Task | ptl (ms) | C (ms) | Rust (ms) | ptl/C | ptl/Rust |
|---|---:|---:|---:|---:|---:|
| fib(41) | 34.240 | 1041.265 | 1586.276 | 0.033x | 0.022x |
| loop3m | 1424.158 | 1046.929 | 969.664 | 1.360x | 1.469x |
| nbody | 2128.615 | 873.092 | 381.947 | 2.438x | 5.573x |
| spectral-norm | 3481.801 | 730.832 | 1232.915 | 4.764x | 2.824x |
| mandelbrot | 926.533 | 601.448 | 791.424 | 1.541x | 1.171x |
| binary-trees | 3867.047 | 852.722 | 2350.273 | 4.535x | 1.645x |
| list-sort | 396.807 | 954.945 | 321.223 | 0.416x | 1.235x |
| points | 5.101 | 607.178 | 2.991 | 0.008x | 1.705x |

The fib and points results benefit from compiler transformations specific to those kernels; they do
not establish general native superiority. The measured P8 target of ptl at or below both C and Rust
is met on **1 of 8** long tasks, according to the [P8 report](../../potato_lang/tests/yukon_p8/measurements.txt).
