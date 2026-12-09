# Phase A elicitation: the desire-path table (DESIGN-YUKON E4, run 1)

Date: 2026-10-09. Work package E4 of `docs/DESIGN-YUKON.md` §6.7, method of
`learning-new-language.md` (LN) §6.1, decision rule LN §4 rule 1 with the 3% threshold of
DESIGN 7.2 / LN §6.7. Raw data: `bench/agents/results/phaseA/` (per-attempt JSONL per model,
`desire_paths.json`, `desire_paths.md`, every draft as `.ptl` under `drafts/` with `index.jsonl`).

## TL;DR

- 300 first drafts requested (5 models × 20 dev tasks × 3 samples); **231 usable**. The opencode Go
  plan hit its weekly quota mid-run (HTTP 429), so DeepSeek V4 Pro gave 14 drafts (14 tasks, 1 each)
  and Kimi K3 gave 37 (all 20 tasks). Shares below use the 231 usable drafts (3% = 6.9 drafts).
- With only the 5-line brief, models write Yukon-shaped code: 97% of drafts use `let`, 97% close
  blocks with `end`, 99% read input with `input()`. Most of §2.14's foreign forms (`def`, `import`,
  `class`, `try`, `&&`, `else if`, `.format`, `raise`, `sys.*`, `np.`) **never appeared**: the brief
  names them, so they do not surface. They stay in §2.14 (the spec page will say the same things).
- **Forms ≥ 3% of drafts (rule 1 classification, fed to F5):**
  1. trailing `:` on block headers, **43.7%**, all 5 models → **accept** (W510, already in §2.14).
     The brief says "close every block with `end`"; GPT-6.1-Sol (41/60) and Sonnet (39/60) still add `:`.
  2. `let` name changed later (`xs.append`, `xs[i] = v`, `x += 1`), **26.8%**, all 5 models →
     **conflict, needs a design call** (see "Open design question").
  3. parameter changed inside its function, **7.8%**, all 5 models → **reject** (E107, as designed).
     Many of these rely on Python aliasing (backtracking on a shared `cols` list, a `pos[0] += 1`
     counter box): accepting them would change the output silently.
  4. `'text'` single quotes, **4.8%**, all 5 models → **accept** (W512, already in §2.14).
  5. lowercase `true`/`false`, **4.3%**, 3 models (Sonnet 7/60) → **accept** (W513, already in §2.14).
  6. methods Yukon does not list, **3.9%** (`.isascii`, `.bit_length`, `.read` from `open(0).read()`)
     → **reject** as forms; API gaps go to R2 (below).
- Under 3% (error + fix, do not grow the grammar): truthiness `if xs` (2.2%), builtins Yukon lacks
  (2.2%, `open`, `bytearray`), Lua `then` (0.9%), block without `end` (0.9%), `== None` (0.4%,
  stays accepted per §2.14), `for let i in ...` (0.4%, new).
- **The logic is right; the surface is the problem.** A Python "shadow" of each draft (accepted
  forms rewritten, `end`/`let`/`var` removed) passes all tests for **228/231 (98.7%)** drafts. A
  strict one-shot estimate under today's design (shadow passes and no error-class form) is
  **158/231 (68.4%)**; with `let` mutation accepted it is **197/231 (85.3%)**. `let` mutation alone
  blocks 39 otherwise-correct drafts, and co-occurs with other error forms in 23 more.

## Setup

- Arm `A0` in `bench/agents/arms.json`: no spec, this brief only (5 lines), then the B1 task prompt
  (one fenced code block, stdin/stdout, no tools), `--repairs 0`:

  ```
  PotatoLang (ptl) 2.0 "Yukon" is a new programming language for AI agents.
  Write Python 3: the same expressions, numbers, strings, f-strings, lists, dicts, sets, tuples, comprehensions, lambda and built-in functions, with Python's meanings.
  Close every block with `end`; functions are `fn name(params)` ... `end`; records are `type Point(x: float, y: float)`.
  Declare every name with `let` (cannot change) or `var` (can change) before its first use.
  No classes, no try/except, no imports; `fail("msg")` stops the program with an error.
  ```

  The brief is the §3.9 identity line expanded to 5 lines. LN §6.1's example brief was phase-1
  (`say`); a Yukon brief is the right S0 for Yukon.
- Models and CLIs (`bench/agents/phase_a.sh`), tool default temperature and effort:
  Sonnet 5.5 and Haiku 5.5 (`claude -p --output-format json --tools "" --strict-mcp-config
  --setting-sources "" --disable-slash-commands`; without these flags each call loaded ~278k
  tokens of tool/MCP context), GPT-6.1-Sol (`codex exec --json -s read-only`), DeepSeek V4 Pro
  and Kimi K3 (`opencode run --format json`, token usage read from opencode's DB by `oc_wrap.py`).
  No draft used a tool (checked in the Codex and opencode event streams).
- Checker: a frozen copy of `potato_lang/target/release/potato` (sha256 prefix `9b9a9fed0d847845`).
  It still has the phase-1 grammar and stops at the first error, so **0/231** drafts pass it
  (E101 121, E112 109, E117 1). The table is therefore built by a lexical scanner
  (`bench/agents/desire_paths.py`), not from compiler codes. LN §6.1's "parse rate under a lenient
  grammar" is approximated by the shadow parse rate (230/231 before the `for let` rewrite, 231/231 after).
- Dev tasks only (`sets/dev.txt`). Run: 2026-10-09, 14:15–14:36 GST.

## Desire-path table

Counts are drafts containing the form at least once; "Occ." counts occurrences. Model columns:
deepseek = DeepSeek V4 Pro (14 drafts), gpt = GPT-6.1-Sol (60), haiku = Haiku 5.5 (60), kimi =
Kimi K3 (37), sonnet = Sonnet 5.5 (60). "Rule 1": `one` = the form has exactly one meaning in Yukon
and it is what the writer meant; `differs` = meaning differs, is ambiguous, or the feature does not
exist. Decision: ≥ 3% and `one` → accept (warning + machine fix, `fmt` normalizes); ≥ 3% and
`differs` → error + fix; < 3% → error + fix (or keep accepted if §2.14 already accepts it).

| # | Form | Drafts | Share | Occ. | Models | deepseek | gpt | haiku | kimi | sonnet | Origin | Rule 1 | Design today | Decision |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | trailing `:` on block header | 101 | 43.7% | 719 | 5 | 9 | 41 | 2 | 10 | 39 | Python | one | W510 accept | ACCEPT (W + machine fix) |
| 2 | `let` name later changed (reassign, `+=`, `xs.append`, `xs[i] =`) | 62 | 26.8% | 265 | 5 | 1 | 32 | 11 | 2 | 16 | JS `const` / phase-1 ptl | one (conflict) | E107 reject (fix: var) | CONFLICT: rule 1 says accept, §2.2 says E107 |
| 3 | parameter changed inside its function | 18 | 7.8% | 100 | 5 | 1 | 4 | 5 | 2 | 6 | Python | differs | E107 reject | REJECT (error + fix) |
| 4 | `'text'` single-quoted string | 11 | 4.8% | 48 | 5 | 1 | 4 | 3 | 1 | 2 | Python | one | W512 accept | ACCEPT (W + machine fix) |
| 5 | `true/false/none/null/nil` lowercase literals | 10 | 4.3% | 25 | 3 | 0 | 0 | 1 | 2 | 7 | JS/Rust/Lua/ptl-1 | one | W513 accept | ACCEPT (W + machine fix) |
| 6 | method Yukon does not list (`.isnumeric()`, `.rsplit()`, ...) | 9 | 3.9% | 9 | 4 | 0 | 6 | 1 | 1 | 1 | Python | differs | T303 / R2 gap | REJECT (error + fix) |
| 7 | truthiness: `if xs`, `if not s`, `while queue` on non-bool | 5 | 2.2% | 18 | 4 | 0 | 1 | 1 | 2 | 1 | Python | differs | T308 reject (fix: len(xs) > 0) | rare: error + fix |
| 8 | call of a builtin Yukon does not have (`next`, `iter`, `hex`, `Counter`, ...) | 5 | 2.2% | 8 | 1 | 0 | 5 | 0 | 0 | 0 | Python | differs | E105 / R2 gap | rare: error + fix |
| 9 | `then` / `do` after a header | 2 | 0.9% | 6 | 1 | 0 | 0 | 0 | 0 | 2 | Lua/Ruby | one | new | rare: error + fix |
| 10 | block without `end` (Python indentation only) | 2 | 0.9% | 2 | 1 | 0 | 0 | 0 | 0 | 2 | Python | differs | E122 reject (machine fix) | rare: error + fix |
| 11 | `x == None` / `x != None` | 1 | 0.4% | 1 | 1 | 0 | 1 | 0 | 0 | 0 | Python | one | W517 accept | keep accepted (design) / rare |
| 12 | `for let x in ...` / `for var x in ...` | 1 | 0.4% | 1 | 1 | 0 | 1 | 0 | 0 | 0 | JS/Swift | one | new | rare: error + fix |

Detectors with zero hits: `def`, `import` (any), `class`/`@dataclass`, `try`, `with`, `yield`,
`if __name__`, loop `else`, `match`, walrus, `nonlocal`, decorators, nested `fn`, `{}`/`;`, `++`,
`&&`/`||`/`!`, `else if`, `end` before `else`, extra `end`, `function` keyword, Rust/JS forms,
phase-1 `say`/`ret`/`..`, undeclared assignment (E109), redeclaration, `is` with a value, bare pure
call (E124), `%` formatting, `print x`, `print(file=)`, `.format`, `raise`, `global`, `pass`,
`sys.*`, typing generics, `np.`/`torch.`, `float('inf')`.

## API names Yukon does not have (for R2 / `builtins.toml`)

| Name | Drafts | Models | Proposal |
|---|---|---|---|
| `.isascii()` | 3 | GPT, Sonnet, Kimi | add (Python str method, one meaning; Caesar/char tasks need it) |
| `int.bit_length()` | 3 | GPT | add (one meaning; cheap) |
| `open(0).read()` / `open(...)` | 3 | GPT | E105 with machine fix → `read_all()`; `open` stays out (use `read_file`) |
| `bytearray` | 2 | GPT | not added; E105 hint → `list[int]` |

No draft used `read_all()`, `read_lines()`, `sys.stdin`, `type` records, `test` blocks or `fail()`.
`input()` covers every stdin need in these tasks. `collections`, `heapq`, `itertools`, `re`, `math.comb`
etc. did not appear (the brief says "no imports").

## Idioms

| Idiom | All | deepseek | gpt | haiku | kimi | sonnet |
|---|---|---|---|---|---|---|
| stdin: input() | 228 | 14 | 57 | 60 | 37 | 60 |
| stdin: read_all() | 0 | 0 | 0 | 0 | 0 | 0 |
| stdin: read_lines() | 0 | 0 | 0 | 0 | 0 | 0 |
| stdin: sys.stdin | 0 | 0 | 0 | 0 | 0 | 0 |
| stdin: open(0) | 3 | 0 | 3 | 0 | 0 | 0 |
| canonical: fn | 77 | 5 | 13 | 27 | 15 | 17 |
| canonical: end | 225 | 14 | 60 | 55 | 37 | 59 |
| canonical: let | 224 | 13 | 60 | 57 | 34 | 60 |
| canonical: var | 200 | 13 | 56 | 50 | 37 | 44 |
| canonical: type record | 0 | 0 | 0 | 0 | 0 | 0 |
| canonical: f-string | 81 | 2 | 27 | 23 | 14 | 15 |
| canonical: test block | 0 | 0 | 0 | 0 | 0 | 0 |
| canonical: fail() | 0 | 0 | 0 | 0 | 0 | 0 |
| canonical: lambda | 10 | 0 | 1 | 3 | 2 | 4 |
| canonical: comprehension | 37 | 2 | 0 | 18 | 3 | 14 |
| style: top-level fn main() called | 8 | 0 | 0 | 3 | 3 | 2 |

## Per model

| Model | Drafts | Empty | Used tools | Mean lines | Mean out tok | Phase-1 check pass | Shadow parses | Shadow passes tests | Strict est. pass | No foreign form |
|---|---|---|---|---|---|---|---|---|---|---|
| deepseek-v4-pro | 60 | 46 | 0 | 44.4 | 8480 | 0/14 | 14/14 | 14/14 | 13/14 | 5/14 |
| gpt-6.1-sol | 60 | 0 | 0 | 37.2 | 370 | 0/60 | 60/60 | 60/60 | 27/60 | 6/60 |
| haiku-5.5 | 60 | 0 | 0 | 38.0 | 2259 | 0/60 | 60/60 | 58/60 | 44/60 | 43/60 |
| kimi-k3 | 60 | 23 | 0 | 42.5 | 2599 | 0/37 | 37/37 | 37/37 | 32/37 | 20/37 |
| sonnet-5.5 | 60 | 0 | 0 | 32.5 | 646 | 0/60 | 60/60 | 59/60 | 42/60 | 13/60 |

"Strict est. pass" = shadow passes the tests and the draft has no form from the error class
(everything with rule 1 `differs`, plus `let` mutation as §2.2 stands today). It is an estimate of
one-shot pass once the F-stack lands, not a measurement. DeepSeek's mean output tokens include
reasoning (8.5k per draft).

## Open design question: deep `let`

§2.2 makes `let` deeply immutable, so `let xs = []` followed by `xs.append(x)` is E107. 62 drafts
(26.8%, every model; 32/60 for GPT-6.1-Sol) do this or reassign/`+=` a `let`: 136 method mutations,
129 assignments. Models read `let` as JavaScript `const` / phase-1 `let` (binding fixed, contents
change), even though the brief says "`let` (cannot change)".

- Rule 1 says accept: under value semantics nothing else can see the value, so `xs.append(x)` on a
  `let` has one meaning, and it is the writer's.
- §2.2 says reject (E107, machine fix `let` → `var`).
- Options: (a) keep E107 and its machine fix; the check loop fixes it in one round, but one-shot
  loses ~17 points (68.4% → 85.3% in the estimate). (b) Make it a warning (W5xx) with the same
  machine fix and let `fmt` rewrite `let` → `var`: one-shot code runs, canonical code keeps the
  `let`/`var` distinction. (c) Keep E107 and spend a spec line on it ("`let` values never change,
  not even by `append`: use `var`") and re-measure after F1.
- Recommendation: (b) for content mutation and `+=`/reassignment of locals; it costs nothing in
  safety under value semantics. Parameter mutation (row 3) must stay E107 because there the writer
  usually expects aliasing. This needs an owner decision before F7 fixes the E107 rules.

## For F5 / A1 / A3

- No new accepted form reaches 3%. The §2.14 accept rows W510, W512, W513 are confirmed by data;
  the other accept rows had no hits under this brief (keep them: they are cheap and the brief, not
  the models, suppressed them).
- New rare forms (error + machine fix, no grammar growth): `for let/var x in` → `for x in`;
  `if c then` / `while c do` → drop the word (could share W510's fix); `open(0).read()` → `read_all()`.
- Corpus: `bench/agents/results/phaseA/drafts/` holds all 231 drafts; `index.jsonl` lists each
  draft's forms and `only_accepted_forms` (72 drafts whose only foreign forms are §2.14-accepted:
  the set for F5's "≥ 90% clean after `fmt` + `fix`" test). A1/A3 run their fix invariant on all 231.

## Limits

- DeepSeek (14 drafts) and Kimi (37) are under-sampled: the opencode Go plan's weekly limit stopped
  them. Their shares are noisy; re-run them when the quota resets (same command, `PHASE_A_MODELS=
  "deepseek-v4-pro kimi-k3"`, then concatenate or re-run the analysis on all files).
- The scanner is lexical and scope-insensitive. `let` mutation and parameter mutation can be
  over-counted when one name is a `let` in one function and a `var` in another; truthiness is a
  heuristic (a name assigned a non-bool value). Spot checks of each ≥ 3% row found no false
  positives; one false positive (`[::-1]` read as Rust `::`) was fixed before the final run.
- The shadow models Python semantics, not Yukon's (no value semantics, no overflow error), so it
  over-estimates pass for drafts that rely on aliasing (row 3).
- One brief only. LN §6.7: "desire paths move once the spec exists". Re-run after F5 and after F1
  (E4), with arm S1 and the new spec page, and compare.

## Re-run

```sh
PHASE_A_PAR=3 PHASE_A_JOBS=2 bench/agents/phase_a.sh
python3 bench/agents/desire_paths.py bench/agents/results/phaseA/A0_*.jsonl \
  --json bench/agents/results/phaseA/desire_paths.json --md bench/agents/results/phaseA/desire_paths.md \
  --export bench/agents/results/phaseA/drafts
```
