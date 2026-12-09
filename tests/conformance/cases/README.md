Candidate/reduced disagreements are written here by `run.py` as paired `.ptl`
and `.json` files. A candidate is provisional until `--recheck` runs against a
rebuilt binary. Metadata distinguishes confirmed, stale and duplicate cases.
`recheck.json` lists the distinct confirmed reductions; `FINDINGS.md` explains
their ownership and likely cause. Reports count duplicate occurrences separately.

Run any source independently with `potato run FILE --tier interp|vm|jit --json`.
For eager JIT use `PTL_TIER_AFTER=1,1`. For native C use `potato bake FILE --to exe`
and execute the result with `--json`. For assembly use `potato bake FILE --to asm`
then assemble/link as documented in the parent README.
