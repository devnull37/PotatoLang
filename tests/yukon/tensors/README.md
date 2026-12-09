# M3 tensor acceptance

This directory contains 150 NumPy-backed tensor golden programs and 10 fault programs. Their
`.out` files come from NumPy, never from the implementation. Floating values are compared with
`rtol=1e-5, atol=1e-6`; list topology, tuple shapes, dtype strings, integers, and booleans are exact.
`generate.py` reproduces the corpus. The seeded differential suite adds 1,332 cases with empty
and scalar shapes, reversed/transposed views, boolean masks, broadcasting, reductions, matmul,
NumPy-written Fortran `.npy` files, and snapshot-preserving mutation.

Run all checks with a Python environment containing NumPy:

```sh
M3_PYTHON=/path/to/numpy/python tests/yukon/tensors/check.sh
```

The runner depends on the real F4 parser and `ptl_rt`, in its own crate so `ptl_rt` has no dependency
on the frontend. It is a **test adapter for straight-line tensor programs**, not the R3 interpreter
or P1 VM. It rejects unsupported statements/expressions instead of silently skipping them. The
shared runtime tests also check COW, exact i64 handling past 2**53, all-dtype `.npy` round trips,
injected host I/O, shared Philox RNG, full-reduction/loss scalar results, signature coverage, and
shape-bearing X402 faults. Existing R1/R2 tests run unchanged.

These goldens have their own adapter because R3/P1 are not present in this checkout. They do not
have R5 `.expect.json` files: R5's current stdout comparison is byte-exact, whereas tensor results
require a tolerance. Whole-program tier conformance must use this corpus after R3/P1 adopt M3 and
R5 handles tensor tolerances.
