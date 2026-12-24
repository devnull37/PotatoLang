# PotatoLang, Blood and Rattle

Three new projects have the same starting point: a model writes most of the code now, so how do you trust it?
They give three different answers. This page says what each one is for, where PotatoLang is better and
where it is not. It uses only what the projects say about themselves, as of 23 December 2026;
"not found" means that we did not find it there.

| | PotatoLang | [Blood](https://github.com/anomalyco/blood) | [Rattle](https://github.com/anthropics/rattle) |
|---|---|---|---|
| Answer to "can I trust it?" | run it where it can do no harm, and test it with many inputs | catch more in the compiler and in tests | prove it, down to the machine code |
| You write | plain Python 3 | a new systems language | a Rust-like language, and proofs in AnTT |
| Result | a value, in the same process, after microseconds | a native program or WebAssembly | a native program for x86-64 Linux |
| Code you do not trust | the purpose of the project: no files, network, environment or processes, and limits on work, memory, time and output | no sandbox for a whole program; packages get no host access and no native code until you grant it, and one with `allow_ffi` has all privileges | "should not be used for deployment or verification of untrusted or malicious code" |
| Property tests with small counterexamples | `potato verify` | built in | not the approach: proofs |
| Model checks: every state, something always happens in the end, the real code does the same as the model | `potato verify` | built in | proofs |
| Every order of concurrent tasks, with replay | `potato verify`, for `async` tests | built in | not found |
| Proof for every input | `potato verify` finds one itself for a part of Python: whole numbers, conditions, loops with an invariant, short lists. It is about the Python code | only for finite models | yes, this is its strength: any property that you can prove, down to the bytes of the program |
| Runs only the tests that an edit can change | yes, `(saved)` | yes | not found |
| Says what a function can touch before it runs | `potato effects` reads it from the code; `@needs('files')` sets a limit | typed effects: the compiler demands them | not found |
| Tells you what your tests miss | `potato verify --mutants` changes your code for you | you write the broken version yourself | not needed for what is proved |
| Speed of numeric loops | JIT, far above CPython, below native code | native, LLVM | native, own verified backend |
| Use from another program | Rust, C, Python, Node.js, MCP, browser | C interface | C interface, but then no theorem covers the whole program |
| Setup | one binary | one binary, and Clang on Linux | build the compiler: four to six hours on 12 cores |
| Status in its own words | see [the changelog](../../CHANGELOG.md) | "early pre-alpha" | "Research preview. Not maintained" |

## Choose PotatoLang when

- A model or a user writes code, and your program must run it now: tool calls, data questions, formulas,
  plugins, evaluation of model answers.
- The code is Python and must stay Python.
- You need to know that a run stops: the work limit is exact, the other limits stop the run soon after they are reached, and `try` cannot catch them.
- You want the tests of Blood for a Python function, without a port to another language
  ([how `potato verify` works](../../skills/ptl/references/verify.md)).

## Choose Blood when

- You build a native program: a server, a command line tool or a user interface, and you want it fast.
  A native program is faster than Python in PotatoLang, and this does not change.
- You want effects and ownership in the types. The compiler of Blood knows what each function needs, because you
  write it down. `potato effects` reads plain Python and can say `unknown` or `perhaps`; the sandbox is what enforces.

## Choose Rattle when

- One small part must be right for every input, and the work of a proof is worth it. A proof in Rattle can be about
  bytes, memory, tables and algorithms of any kind, and it covers the machine code.
- `potato verify` proves much less: it needs no work from you, but it stops at floats, text and long lists, and then
  it says so. Its proofs are about the meaning of the Python code. They trust the prover, the interpreter and the machine.

## The same idea in each one

A month is a number from 1 to 12. Blood has a type for it:

```
type Month = u8 where self >= 1 && self <= 12
```

In Python the standard library has the notation already, and `potato verify` reads it. The set is small, so every case runs:

```python
from typing import Annotated

type Month = Annotated[int, range(1, 13)]


def days(month: int, leap: bool) -> int:
    if month == 2:
        return 29 if leap else 28
    return 31 if month in (1, 3, 5, 7, 8, 10, 12) else 30


def prop_days(month: Month, leap: bool):
    assert 28 <= days(month, leap) <= 31
```

```
ok      prop_days  all 24 cases
```

## A proof without a proof language

A bill is split between people, and no cent may get lost. The amount can be any whole number, so no number of test
runs is enough:

```python
from typing import Annotated
from ptl_verify import Between


def share(cents: int, people: int, who: int) -> int:
    each, rest = divmod(cents, people)
    return each + (who < rest)


def prop_nobody_pays_much_more(cents: int, people: Annotated[int, Between(1, 12)], who: Annotated[int, Between(0, 11)]):
    assert 0 <= share(cents, people, who) * people - cents + people <= 2 * people
```

```
ok      prop_nobody_pays_much_more  proved for every input
```

When there is no proof, `potato verify --prove` gives the reason, such as `it computes with a float`.

## From a saved file to the test result

The same small project in Blood and in Python, one function changed, then `blood test` and `potato verify` in turns:

| Median time after an edit | `blood test` | `potato verify` | `potato verify --no-cache` |
|---|---|---|---|
| 4 tests | 730 ms | 64 ms | 194 ms |
| 301 tests | 639 ms | 82 ms | 1689 ms |

Both tools keep the results of tests that the edit cannot change. Without the saved results, PotatoLang runs all tests and
looks for the proofs again, and then Blood is faster on the large project. The first run of all took 3.7 s and 2.2 s with
Blood, 0.2 s and 1.7 s with PotatoLang. The projects are tiny and the machine was shared and busy, so this measures
the tools and not the speed of your program: Blood makes native code, and that is faster than Python in PotatoLang.
[The numbers](../../bench/compare/measurements.txt) and [the program that measures them](../../bench/compare/edit_loop.py).

## What we did not compare

There is no table for the speed of programs in the three. Blood publishes its own numbers against native tools, from a shared
machine and marked "exploratory". Rattle publishes preliminary numbers for its examples, such as a verified
zlib against libdeflate, also from machines that other programs were using. PotatoLang publishes
[its numbers against CPython](../../bench/sandbox/measurements.txt) with the program that measures them.
A fair table needs the same programs on one quiet machine, and we have not done that.
