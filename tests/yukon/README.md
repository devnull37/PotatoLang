# Yukon conformance corpus (WP R5)

The corpus pins down what a Yukon program must print, which exit code it must give, and which
diagnostic it must report. Every tier (interp, VM, JIT, asm) must pass all of it
(`docs/DESIGN-YUKON.md` §6.3 R5, §7.3 "Correctness" gate).

| Category | Cases | What it holds |
|---|---|---|
| `pydiff/` | 159 | The **Python-diff set**: programs valid in Yukon and, after the mechanical rewrite below, in Python. Their stdout is CPython 3.13's stdout. |
| `codes/` | 205 | Error codes, wrong/right: `*_wrong` must give the code at the line; `*_right` must run clean (and, for warnings, must *not* give the code). E1xx, R2xx, T3xx, X4xx, W5xx. |
| `traps/` | 46 | Trap probes (E3 / LN §6.3 list): each trap is either Python-identical (CPython oracle) or caught (a diagnostic). Value-semantics cases are the documented divergences from Python. |
| `spec/` | 69 | 50 cases, one per construct of §2 plus the §0 example, and `spec/f1/`: the 19 spec-page blocks of WP F1 (`examples/spec/`), copied by `import_spec.py` with F1's expected stdout. |
| `examples/` | 16 | The 16 phase-1 examples, migrated by hand to Yukon. |

Total: 495 cases; 218 have a CPython oracle, 267 a hand-written one, 10 are pending (random output).

## Case format

A case is `NAME.ptl` plus `NAME.expect.json`, and optional `NAME.out` (expected stdout) and
`NAME.in` (stdin). Files without `.expect.json` (such as `spec/lib_shapes.ptl`, a module that
`spec/import_sibling.ptl` imports) are not cases.

```json
{"oracle": "hand", "exit": 1, "check": [{"code": "E107", "line": 2}], "fix": "machine",
 "error": {"code": "E107", "line": 2}}
```

| Field | Meaning |
|---|---|
| `oracle` | `cpython`: `.out` comes from `regen_python.py`. `hand`: `.out` is written by hand. `pending`: stdout is not compared (random output); exit code and error still are. `blessed`: `.out` was taken from a tier with `run.py --bless`. |
| `exit` | Expected exit code of `potato run` (and of the program). Default: 1 if there is an error, else 0. |
| `check` | Diagnostics of `potato check --json`, as `{code, line}` (line = start line of `at`; without `line`, any line matches). **Errors** (E, T, X, R, A, I) must match exactly as a multiset. **Warnings** (W) must be present; other warnings are allowed. |
| `absent` | Codes that must not appear (used by the `*_right` cases of warnings). |
| `fix` | The first `check` diagnostic must offer a fix with this `app` (`machine`, `maybe`). |
| `error` | The diagnostic of the run (`ptl.run/2` `error`). Default: the first error in `check`, because a run with a static error stops before it starts. Runtime faults (R2xx, X406) are only here. |
| `py_prelude` | The CPython conversion adds tiny Python versions of `spud`, `read_all`, `read_lines`, `parse_int`, `parse_float`. |
| `run` | `false`: do not run the program on any tier (it needs data files); only `check` must pass. |
| `timeout` | Seconds per run (default 30). |

Exit codes follow §2.16: a check error or a fault gives 1; `exit(n)` gives n.

## The Python-diff rewrite (`pyconv.py`)

The Yukon file is the source of truth. `pyconv.py` turns it into Python line by line: it drops
`end` lines, writes `fn` as `def`, drops `let `/`var ` (also `var` in front of parameters), adds
the `:` to block headers, turns `test "x"` into `if False:`, turns `type P(...)` into a
`@dataclass(unsafe_hash=True)`, and adds `import math, json, time` (and `inf`) when the program
uses them. It refuses `random`, `fail`, `draw potato`, tensors, `fn(...)` types, sibling imports
and the random easter eggs, because CPython cannot be the oracle for them.

(§6.3 says "valid in both after mechanical `end` insertion". A Python file never contains
`let`/`var`, so the rewrite goes the other way: Yukon → Python. The content is the same claim.)

The Python-diff programs keep to the part of Python where Yukon means exactly the same:
no aliasing through mutation (value semantics), no truthiness, no big ints, no NaN, no printed
sets or dict views, no `+` between `str` and a number, no global assignment from a function,
no late-binding closures, one type per variable, one return type per function.

## Tools

```sh
python3 tests/yukon/run.py -v                    # all tiers; pass rates per tier and category
python3 tests/yukon/run.py --tiers interp --category codes -vv
python3 tests/yukon/run.py --json                # ptl.corpus-report/1 for CI
python3 tests/yukon/regen_python.py              # rewrite CPython outputs (needs python3.13)
python3 tests/yukon/regen_python.py --check      # CI: fail on a stale .out or a broken case
python3 tests/yukon/regen_python.py --show pydiff/algo_lcs.ptl   # print the Python program
python3 tests/yukon/import_spec.py               # copy F1's examples/spec/*.ptl into spec/f1/
python3 tests/yukon/add_cases.py BUNDLE          # unpack a text bundle of new cases (see its --help)
python3 tests/yukon/run.py --potato tests/yukon/selftest_mock.py   # self-test of run.py: must be 100%
```

`run.py` reads the tier commands from `tiers.json`. A tier whose flags the binary does not
understand is "unavailable". With the 2.0-alpha binary the runner falls back to the `legacy`
commands (`--tree` for interp, the default VM), so today's numbers are a baseline only:
the alpha binary does not parse Yukon. The asm tier runs `potato bake FILE --to asm --run`
in raw mode: stdout is the program output, and the code comes from stderr.

Use `--bless TIER` for pending cases once the Philox RNG (R2) exists: it writes `.out` from the
tier when exit code and error already match. Review the diff before you keep it.

## Decisions the corpus makes where the design leaves a detail open

The implementing WPs must check these. If one is wrong, change the case, not the tier.

- Line of a diagnostic: E103 points at the header that is never closed; E112 for `{`…`}`
  blocks is **one** diagnostic at the `{` line; E122 for Python-only indentation is one
  diagnostic at the first dedented line; T304 points at the return that disagrees.
- `W520` (`raise E("m")`) is a warning, so the program runs and stops with R216 at that line.
- `let xs: list[int] = []` (annotated bindings) and zero-argument lambdas are valid.
- f-string specs: `0` padding (`{7:03}`, `{5:08b}`) and `.N` on strings follow Python.
- Full reductions of a tensor (`sum(a)`, `mean(a)`, `max(a)`) and `value_and_grad` losses return
  `float`; tensor `repr` is `tensor([1.0, 2.0], f32)`; `x.shape` is a tuple.
- `int` → `float` promotion in `dist[u] + w` where `dist` holds floats and `w` is an int.
- A function local may reuse a top-level name; a `let` inside a loop body is made again each
  pass; names made in an `if` body are visible after it (phase-1 scope rules, kept).

## Migrated examples

`examples/` has the 16 phase-1 programs in Yukon. The 8 programs without randomness give the same
stdout as `examples/*.out`, with one documented change: `sack_sort` line 14 prints the list of
strings with Python quotes (`['Desiree', ...]`). Names that clash with Yukon keywords or builtins
are renamed (`pass` → `sweep`, `sum`/`div`/`mod` → `total`/`quotient`/`remainder`,
`next` → `following`). `ask_num` becomes a small `ask_number` helper on `parse_int`, because the
phase-1 version asked again on bad input. The 8 random programs are `pending`.
