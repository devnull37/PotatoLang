# BENCH-W: wider Yukon benchmarks

Twelve deterministic, single-threaded workloads with ptl, C, safe Rust and Python
sources. These are original Benchmarks Game **style** workloads, not the upstream
programs or official scores. All accept `N SEED` on argv, generate their input inside
the timed process, and print one decimal checksum plus a newline. Input generation,
allocation, computation, output and startup are included; builds are excluded.
The output depends on every result and on a runtime seed. No volatile, black_box,
unsafe Rust, closed-form special case, multithreading or external toolchain is used.
`pidigits` is skipped: SPEC.md specifies signed 64-bit integers, not big integers.

| Task | Algorithm and representation |
|---|---|
| fannkuch-redux | Enumerate permutations, copy and reverse prefixes, alternating checksum and maximum flips; N is permutation width |
| fasta | Integer LCG, four cumulative probability thresholds, character fragments joined into a string, ordered checksum |
| k-nucleotide | Generated DNA, string slices of length 1/2/3/4/6, string-key linear-probing hash table |
| reverse-complement | Generated 15-symbol IUPAC DNA, reverse scan, complement lookup, join and checksum |
| json-roundtrip | Generated JSON array of integer pairs, decimal scanner into a flat integer list, serialize the identical restricted schema |
| word-frequency | Generate words, join text, split, count using string-key linear-probing hash table |
| record-sort | Two-field records; identical bottom-up heapsort by unique key; order-sensitive payload checksum |
| matrix-multiply | Flat row-major lists of doubles, identical i/j/k triple loop; no BLAS/transposition/FMA |
| grid-dp | Full flat integer cost and DP tables, minimum-cost right/down path, checksum of all cells |
| csv-aggregation | Generate unquoted integer CSV, split lines/fields, parse, sum/count by 64 groups |
| string-building | Decimal row fragments in a list, join once, ordered checksum |
| hash-map | Integer-key linear-probing table, insert/increment then replay all generated keys for lookups |

The maps have fixed capacities, polynomial hash, identical collision resolution and
slot traversal in all four sources. They are hash maps, not direct-address arrays:
keys must compare equal and collisions advance one slot. This avoids comparing
CPython perturbation, Rust SwissTable and ptl's compact dict as though those were
identical algorithms. `idiomatic/` additionally contains ordinary typed ptl dict,
`json.loads/dumps`, `csv.loads` and `sorted(key=...)` versions, and matching Python companions. These
API probes are evidence about practical support, separate from the matched-kernel
tables; no C/Rust library-equivalence speed claim is made for them. The strict map
implementations are less idiomatic ptl than those companions. This is an explicit
limitation, not a claim that an agent should normally hand-write a hash table.

The JSON scanner handles the generated nonnegative integer-pair schema only; it is
not a general JSON parser, and CSV has no quotes/escapes. The API probes exercise
actual builtin parsers. String iteration/indexing is Unicode-aware in ptl/Python;
all generated input is ASCII, so C byte indexing and Rust safe UTF-8 slices have
identical semantics. Single-character alphabet fragments are immutable shared references in every language; C/Rust do not allocate a heap string for every base. Containers have the same logical shape; object layout,
reference counts, growth policy and allocator are language/runtime costs. C uses
malloc/realloc and Rust uses Vec/String; no object-sharing semantics are tested.
C/Rust valid inputs stay inside signed i64, so no unchecked overflow advantage can
change a result. Scalar matmul inputs are dyadic fractions; the accumulation is
exact at these sizes and its integer checksum is exact across all four languages.

## Reproduce

From the repository root, with gcc, Rust and Python already installed:

```sh
python3 -B bench/wide/run.py build
python3 -B bench/wide/run.py compile
python3 -B bench/wide/run.py smoke
python3 -B bench/wide/run.py calibrate
python3 -B bench/wide/run.py measure --small
python3 -B bench/wide/run.py measure --timeout 60
python3 -B bench/wide/run.py profile
python3 -B bench/wide/run.py idiomatic
python3 -B bench/wide/report.py
python3 -B bench/wide/run.py cleanup
```

Every heavy action automatically re-executes itself through
`PTL_AGENT=wide /root/.cache/ptl-targets/bin/ptl-slot`, inherits the wrapper priority (originally nice 10; changed by the shared scheduler to nice 19 during this task) and pins
CPU 7 (`--cpu` selects another allowed CPU). `cargo build --release --manifest-path
potato_lang/Cargo.toml --bin potato -j 1` uses the private target directory
`/root/.cache/ptl-targets/wide`. The binary and matching static archives are copied
into `/root/.cache/ptl-targets/wide-scratch`, also used for all compiler temporary
files, executables and JIT caches. `PTL_AOT_RUNTIME` points at the private archive.
The driver refuses to rebuild an existing snapshot. `build.json` records build
start/finish/duration and archive/binary hashes: the shared tree changes under
other agents. No existing native benchmark, compiler or runtime file is edited.

C flags: `gcc -O3 -march=native -ffp-contract=off`.
Rust flags: `rustc -C opt-level=3 -C target-cpu=native` (safe Rust only).
The ptl baker's own C flags and compiler versions appear in the raw reports.
`compile.json` includes source and executable hashes, check/test outcomes, compile
times and `PTL_AOT_STATS` coverage. `generated/` preserves actual `bake --to c`
output, including adapters and any VM calls; fallback never counts as native work.

Six lanes are interleaved in rotated order for at least seven fresh-process runs:
C, Rust, Python, default `potato run` with an empty code cache for each process,
default `potato run` after a separate unmeasured cache priming run, and native
`potato bake --to exe`. Both run lanes use **default tiers**, without forcing JIT.
Cold means an empty ptl persistent code cache, not a cold OS filesystem/page cache.
Warm means a primed persistent cache, not an in-process warmed VM/JIT. Cache files
and trace probes show whether that lane actually produced reusable native code.
If a workload falls back to VM, warming a code-cache directory may have no benefit.

Every successful timed run must match the C reference stdout **byte for byte**.
Any mismatch aborts that cohort. Timeout/error evidence is retained; that lane is
stopped for the task and has no median, minimum or ratio. Never call a timeout a
measured 60-second result. The small cohort establishes correctness and diagnostic
ratios. Only the long cohort is eligible for the duration target: minimum C >=300 ms
and median C <=1000 ms. Calibration is provisional on this shared, loaded VPS;
`c_target_met` in the actual seven-run report is authoritative. Failed target rows
are labelled, not silently accepted. Integer N in fannkuch creates coarse factorial
steps, so it may not fit the requested duration interval on this machine.

`small.json`/`long.json` preserve all run order, stdout, stderr, elapsed wall samples,
load, affinity and flags. `profiles/` holds unmeasured small-size source profiles.
`potato profile` currently lacks program-argv forwarding, so the driver profiles a
scratch copy with only the argv driver replaced by literal small N/seed; these
profiles are qualitative attribution evidence, never benchmark timings. Evidence
is saved before `cleanup` removes exactly the two private directories. Shared slot
locks, other agents' processes and caches are untouched.
