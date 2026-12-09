Native P8b comparison: run `nice -n 10 bash potato_lang/tests/yukon_p8/verify-p8b.sh`
from the repository root. The original P8 cohort remains in `measurements.txt`.
The runner compiles ptl with `potato bake --to exe`, C with gcc `-O3 -march=native`,
and Rust with rustc `-C opt-level=3 -C target-cpu=native`; Python runs its source.
Scalar C and ptl use `-ffp-contract=off -fno-math-errno` so C, Rust, Python and ptl keep the same scalar
operation order. Compilation is excluded from execution times and recorded separately.
Seven fresh processes per language run in rotated order. The table shows medians, with
best times and every raw sample saved in `potato_lang/tests/yukon_p8/p8b-short.json`
and `p8b-long.json`. Original benchmarks must produce identical bytes across all four
languages and the VM. Long benchmarks compare the three native languages; Python
and the VM are omitted from their timing. `report-p8b.py` appends P8b to
measurements.txt and updates only the P8 design status from complete saved
benchmark/corpus JSON. Compiler, executable and source hashes are
recorded for each benchmark cohort.
Run with `--cpu N` to pin the entire measurement to an allowed CPU. Startup is included.

`long.py --output PATH` generates larger copies of every four-language fixture.
`run.py --fixtures PATH --languages ptl,c,rust --skip-vm-parity --min-c-ms 300`
rejects the cohort if **any** C sample is shorter than 300 ms. The saved long cohort
uses fib(41), 120M loop iterations, 4.8M nbody steps, spectral-norm n=2400,
mandelbrot 2000x2000, 24,000 trees of depth 13, 6M sorted elements, and 1B points.
`startup.py` separately rotates 101 empty-program runs between C, native ptl and
its `PTL_AOT_EAGER=1` control. The goal is ptl <= C **and** <= Rust for every task;
the aggregate mean does not establish that goal.

These are deterministic equivalents, not imported Computer Language Benchmarks Game
programs. nbody is a softened five-body Newtonian simulation; mandelbrot counts pixels
remaining after 50 iterations; binary-trees allocates complete array-backed binary trees
and recursively checks their nodes. The tree parameter is inferred: a written list[int]
annotation would make the VM rescan the whole list on every recursive call. Each language
uses that same representation and
algorithm. list-sort uses its native comparison sort (C qsort, Rust sort_unstable,
Python sorted, ptl sorted); ptl can use unstable integer sorting because equal integers
are indistinguishable under its value semantics. points builds inline records and tuples.
Rust black_box prevents compile-time evaluation of entire benchmarks. ptl specialization,
guarded affine reduction elimination, buffer reuse and GCC inlining of known inputs are
permitted. Points is now constant-time in native ptl and Rust, so its C workload meets
the duration requirement while ptl/Rust are still sensitive to process startup. C and
Rust omit overflow checks; ptl retains checked semantics through proofs or sticky faults
and bytecode diagnostic replay. Deferred flags alone have not vectorized the hot numeric
kernels; generated C and GCC reports are saved under `p8b-generated/`.
`inspect.py` regenerates those files and records their hashes with the compiler hash.

`generate.py` regenerates the four-language fixtures together. It is not required to
run them. Use the user-required cache/scratch locations, low priority, two cargo jobs and
two test threads. P8b uses `/root/.cache/ptl-targets/p8b` and
`/root/.cache/ptl-targets/p8b-scratch`, with scratch as `TMPDIR`. Its verification
script deletes both on exit after saving durable results. No `/tmp` scratch is used.
