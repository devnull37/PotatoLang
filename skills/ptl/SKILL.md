---
name: ptl
description: Run and test Python in the PotatoLang sandbox. Use when you must run code that a model or a user wrote, need limits on time, memory or files, want property tests, proofs, contracts, model checks or mutation tests for a Python file, want to know what code can touch before you run it, or see `potato`, `ptl_verify`, `ptl.receipt/1` or a code from R222 to R226.
---

# PotatoLang for coding agents

`potato` runs plain Python 3.13 in a sandbox inside one small program: no files, network, environment
or processes unless you allow them, and hard limits on work, memory, time and output. Keep writing
Python. There is no new language to learn.

## Which command

| You want to | Run |
|---|---|
| run a snippet and get a value | `potato sandbox -e 'sum(range(10))'` |
| run a file, get a JSON receipt | `potato sandbox job.py --receipt` |
| give the program a file | `potato sandbox job.py --mount sales.csv=./sales.csv` |
| give the program a value | `potato sandbox job.py --input 'ids=[1, 2, 3]'` |
| find errors without running | `potato check job.py --json` |
| test a function with many inputs | `potato verify job.py` |
| prove it for every input, or see why not | `potato verify job.py --prove` |
| see what code can touch, before a run | `potato effects job.py` |
| see what your tests do not cover | `potato verify job.py --mutants` |
| run one failing case again | copy the `replay:` line of the failure |
| call it as MCP tools | `potato code-mode` (stdio: `run_code`, `check_code`, `sandbox_info`) |
| read more, offline | `potato guide`, `potato guide verify`, `potato guide traps`, `potato guide limits` |

No `potato` yet, or one without `verify`? `cargo install --locked --git https://github.com/devnull37/PotatoLang potatolang`
builds the newest version. From release 2.0.0 on, this installs one without Rust:
`curl -fsSL https://raw.githubusercontent.com/devnull37/PotatoLang/main/scripts/install.sh | sh`.

## The loop

1. Write the function and one property for it in the same file. A property is a function whose name starts
   with `prop_`, with annotated parameters and an `assert`.
2. `potato verify job.py`. A failure shows the smallest inputs that were found and a `replay:` line.
3. Fix the function, not the property. Run the `replay:` line, then the whole file again.
   `proved for every input` is a proof, `200 random cases` is a test. An unchanged test shows `(saved)` and does not run again.
4. `potato verify job.py --mutants`. Each line of the list is a change to your code that no test noticed:
   add an assert for the ones that matter.

```python
from typing import Annotated

type Percent = Annotated[int, range(0, 101)]


def discount(price: int, percent: int) -> int:
    return price - price * percent // 100


def prop_discount(price: Annotated[int, range(0, 1_000_000)], percent: Percent):
    assert 0 <= discount(price, percent) <= price


def test_discount():
    assert discount(200, 10) == 180
```

## When it stops with a code

| Code | Means | Do this |
|---|---|---|
| R222 | the program asked for something that is not allowed | give the data with `--mount` or `--input`; `try` cannot catch it |
| R223 | too much work | look for an endless loop first, then raise `--fuel` |
| R224 | too much memory | process smaller parts, then raise `--memory-mb` |
| R225 | too much time | as R223, with `--timeout-ms` |
| R226 | too much output | print less and return the value as the last expression |
| E100 | syntax error | the message has the line and column |
| R200 to R217 | the program raised an exception and did not catch it | the line has the place and the exception (`R201 ZeroDivisionError`); `--receipt` has the traceback |

`potato explain R223` has more. Do not raise a limit before you know why the program needs it.

## Habits that save a turn

- The last expression is the result. End with `total`, not `print(total)`.
- The clock and the random numbers are fixed. Use `--seed N` for other numbers and
  `--no-deterministic` for the real clock.
- `requests` needs `--allow-host api.example.com`. Other hosts stay closed.
- Packages from PyPI are not there, except an own NumPy. The standard library is.
- Before you use something unusual, read `potato guide traps`: it lists what is different from CPython.
