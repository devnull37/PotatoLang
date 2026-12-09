Generated with `bench/native/inspect.py`; `manifest.json` records compiler,
C source and GCC report hashes. Inspection uses the original fixture sizes;
the long cohort changes only the matched workload constants.

Manual inspection of retained C:

- fib uses unboxed i64 arguments/results, scalar depth and direct recursion.
  It has no list/handle RC, boxed calls or floating-flag publication.
- binary-trees check borrows its list through recursive parameters and lowering
  views. Its body contains no list retain/release or host call. Work retains one
  constant scalar-repeat buffer for the function region and drops it at exit.
  Checked bounds, arithmetic and logical-depth guards remain.
- points constructs records and tuples inline. A guarded affine sum skips all
  but the last iteration; the fallback loop preserves unsafe/unknown cases.
  Its computation has no heap or RC operations.
- numeric arithmetic ORs finite flags into frame locals, publishes to context
  across calls/returns, and checks at loop/import/allocation boundaries.

GCC vectorization is incomplete. The nbody and mandelbrot work functions report
zero vectorized loops. Spectral-norm vectorizes its list initialization loops,
but not the multiply/reduction kernels. Detailed missed remarks name remaining
control flow, dependencies, strict reductions and runtime/COW calls. There is
no claim that the hot kernels have become SIMD.
