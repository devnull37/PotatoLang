# ptl2 Yukon: teaching a brand-new language to agents from one page

Question: Yukon is new, so no model has seen it in training. How do we make agents write it
correctly from a short spec? This note collects the evidence (as of 2026-10-09), turns it into
language-design and spec-writing rules for `DESIGN-2.0.md` / `SPEC.md`, and proposes an
experiment for `bench/agents`. Numbers come from the cited papers; several are 2026 preprints
and were read through their HTML versions, so re-check a figure before quoting it publicly.

## 1. Summary

1. **Without help, unseen languages fail almost completely, and the failures are mostly syntax
   borrowed from known languages.** Zero-shot pass@1 on Gleam/MoonBit is ~0–20% (avg 9%) vs
   ~79% for Python/Java; about two thirds to 90% of failures are syntactic [2]. On Cangjie,
   ~83% of direct-generation failures are "foreign syntax" (Python, Rust, Java, Swift) [1].
2. **A compact, structured syntax sheet is the best single prompt intervention.** A ~2,100-token
   Cangjie syntax sheet took GPT-5 from 4.8% to 50.4% (text-to-code), beating retrieval over
   official docs (25%) and over code (34%) [1]. Our `SPEC.md` (~5.6 kB, ~1.5k tokens) is the
   right size class.
3. **Show, don't tell.** Rules alone help little; code snippets help most. On the unseen
   PyLang, Sonnet 4.5 scored 16.5% with spec rules only, 40.3% with snippets, 58.0% with both
   [3]. On Kalamang, nearly all of the grammar book's value came from its example sentences,
   not its explanations [6]. Grammar-as-text alone is weak: prepending a full BNF did not help in
   Grammar Prompting [5].
4. **After syntax is fixed, the errors move to the library and to semantics.** With the syntax
   sheet, Cangjie "foreign syntax" errors fell to ~30% but API errors rose to 35–42%
   (hallucinated methods such as `substring`) [1]. PyLang's remaining gap is "implementation
   fidelity": models pick the same algorithm as in Python ~79% of the time but express it wrongly,
   and the gap is 2–3x bigger on stdlib-heavy problems [3].
5. **Look-alike with different meaning is the worst trap.** Models do worse on "Python with
   1-based indexing" than on Python, consistently [9]. Every place where Yukon looks like Python
   but behaves differently will produce silent wrong answers, not errors.
6. **The feedback loop recovers a lot, but costs tokens.** Codex CLI + GPT-5 reached 67–77% on
   Cangjie, the best result, at 10–120x the tokens of one prompt [1]. In unfamiliar languages,
   agents spend 1.28–1.69x more tokens than in Python, mostly fixing compile errors [11].
   RustAssistant fixes ~72–74% of real Rust compile errors from diagnostics [13]. So: make
   diagnostics cut the number of rounds (all errors at once, exact fixes).
7. **Design the language so that what models naturally write is valid, then repair the rest.**
   This is SPEAC's central idea [4]: pick a target that LLMs already "speak", and compile/repair
   outputs that fall outside it. MoonBit, built and tested for LLM generation, beats Gleam in every
   prompting and training setting despite ~1/7 of Gleam's GitHub footprint [2][15].

## 2. Evidence table

| Study | Setting | Key result for Yukon |
|---|---|---|
| CangjieBench [1] (2026) | Cangjie, 6 models >200B, direct / syntax sheet / RAG-docs / RAG-code / CLI agents | Syntax sheet (2,146 tokens, 20 categories) best non-agent setting; GPT-5 4.8%→50.4% T2C. Foreign syntax ~83% of direct failures, ~30% with sheet; API errors then 35–42%. Giving a Python reference *lowered* GPT-5 (64.0%→44.5%): negative transfer. Recommends "a concise syntax cheat sheet first", then a small compiler-checked API index. |
| No-resource LLM code [2] (2026) | Gleam, MoonBit; zero-shot, 5-shot, RAG, fine-tune | Zero-shot avg 9%. 5-shot cut syntax errors 15.4%, RAG 8.9%. GPT-4o MoonBit MBPP: 16.5% → 40.5% (5-shot) vs 32.7% (RAG). Examples beat retrieved docs. |
| PyLang [3] (2026) | Synthetic language absent from pretraining; full interpreter source in prompt | Sonnet 4.5: 58.0% vs 87.5% Python. Rules-only 16.5%, +snippets 40.3%. Some instructions *hurt* (adding "use print" dropped Sonnet 4 from 46.6% to 22.2%). Gap ~75% "language barrier"; Python-only successes 32% vs PyLang-only 2%. |
| SPEAC [4] (NeurIPS 2024) | UCLID5 (very low-resource) | Intermediate language the LLM already writes well + automatic repair into the target gives many more syntactically valid programs than RAG or fine-tuning baselines. |
| Grammar Prompting [5] (NeurIPS 2023) | DSLs (SMCalFlow, PDDL, SMILES) | A full grammar in the prompt gave no gain; a *minimal grammar subset per example* did. Models know BNF as a metalanguage. |
| MTOB / Aycock et al. [6] | Kalamang from one grammar book | Gains come from parallel examples; grammar explanations performed poorly for translation (they help for grammaticality judgments). |
| EsoLang-Bench [7] (2026) | Brainfuck, Befunge, Whitespace, Unlambda, Shakespeare | Models at 85–95% on normal benchmarks score 0–11% on equivalent tasks. Truly alien syntax and semantics do not transfer. |
| MultiPL-T [8] | Lua, OCaml, Racket, Julia, R | Quality tracks training data; translating validated Python into the target is an effective way to make data (relevant if we ever fine-tune). |
| Reasoning or Reciting [9] | "ThonPy": Python with 1-based indexing | Counterfactual variants consistently and substantially worse than default. Familiar look + changed meaning hurts. |
| CL-bench [10] (2026) | Learning from provided context (incl. a fictional SDK) | Frontier models solve 17.2% avg; context ignored in 55–66% and misused in 60–66% of failures. Models fall back on priors. |
| Tokenmaxxing [11] (2026) | Agents in Python/Java/Rust/OCaml | OCaml costs 1.28–1.69x Python tokens; the extra goes to compile-error recovery. Models often prototype in Python and then translate. |
| LLMs Love Python [12] (2025) | Language/library choice | Python used in 90–97% of benchmark tasks; Python is the default "thinking language". |
| RustAssistant [13] (ICSE 2025) | Rust compile errors + LLM loop | ~74% of real-world errors fixed with GPT-4 from compiler diagnostics. |
| Typed holes / Hazel [14] (OOPSLA 2024) | Static context from a language server | Type definitions in context are particularly impactful; hallucinations come from missing context. |
| MoonBit [15] | Language designed for LLMs | Evaluates each syntax form by running LLM generation; "tiny syntactic details can dramatically change" output quality. Vendor claims, but [2] supports the outcome. |
| Type-constrained decoding [16] (PLDI 2025) | TypeScript | Cuts compile errors by more than half. Needs control of decoding (local models only). |
| Let Me Speak Freely [17] (EMNLP 2024) | Format restrictions | Strict output constraints can lower reasoning quality. Constrain at check time, not at think time. |
| Package hallucinations [18] (USENIX Sec 2025) | Python/JS | 19.7% of generated package names do not exist; 43% of hallucinations repeat across queries. Repeats are predictable, so they can be mapped. |
| SimPy [19] (ISSTA 2024) | Python with lighter grammar | 10–13% fewer tokens, but **only after training** on SimPy. No zero-shot evidence. Token-lean novel syntax is not free for an unseen language. |
| Context rot [20] (Chroma 2025) | 18 models, long inputs | Accuracy falls as input grows even on trivial tasks; ~300-token focused prompts beat ~113k-token full prompts. Similar-looking distractors hurt most. |
| Many-shot ICL [21] (NeurIPS 2024) | Hundreds of examples | Many examples can override pretraining bias. Possible fallback for hard constructs, at a token cost. |
| llms.txt [22], Svelte [23] | Docs for models | Markdown, H1 + one-line summary + sections + links; Svelte ships full / medium / small variants, small = examples and legacy notes removed. |

### What the evidence does *not* settle

- **Indentation vs `end`.** No study compares them for unseen languages. Python indentation is
  the most-seen form; Lua/Ruby `end` is also common. Edit tools with exact-match replace are known
  to be fragile with whitespace (anecdotal, [24]). Measure it (section 6, arm L).
- **Exact best spec length.** The winning sheet in [1] was ~2.1k tokens. [20] says shorter and
  more focused is better, but too short drops needed constructs. Measure 0.8k / 1.5k / 4k.
- **Whether a "differences from Python" table primes Python.** [1] found a Python reference
  harmful in code-to-code; [3] found the specific chained-indexing rule *helped* when paired with
  snippets. Measure it.

## 3. How models fail on a new language

From [1][2][3][10][11][18], in rough order of frequency at each stage:

1. **Foreign syntax** (first draft): `def`, `return`, `print(...)`, trailing `:` on block
   headers, `for i in range(n):`, `else if`, `{}`/`;`, `True/False/None`, `&&`/`||`/`!`,
   `x = 1` without a declaration, f-strings `f"{x:.2f}"`, `elif` written as `elsif`. These are
   mostly Python, then the language the syntax most resembles (Rust/Swift/Java for Cangjie).
2. **Hallucinated built-ins and methods**: Python names (`str`, `input`, `strip`,
   `startswith`, `sorted`, `enumerate`, `append`, `dict.get`, `items`), method-call style
   (`s.split(",")`, `xs.append(v)`), and names from the look-alike language (`substring`).
   Hallucinated names repeat [18], so a fixed alias table covers most of them.
3. **Look-alike semantics**: code that runs but means something else (integer division,
   `%` sign, rounding, truthiness, indexing base, in-place vs copy). These pass `check` and fail
   tests silently. This is the most expensive class because no diagnostic fires.
4. **Missing library → hand-rolled code**: when an op is missing (maps, sort by key, read all
   input), models write long manual code and make implementation errors [3].
5. **Ignoring the spec**: models revert to priors even when the context has the answer [10],
   especially deep in a long prompt [20].
6. **Agent behavior**: write in Python first, then translate [11]; loop on compile errors; keep
   editing after tests pass.

## 4. Design rules for Yukon

### Rule 1: Desire paths. Make the likely spelling valid when it has exactly one meaning.

Parse leniently, print canonically. `potato fmt` keeps principle 0.1 ("one way") for *output*;
the parser accepts known foreign spellings whose meaning is unambiguous, emits a warning with an
exact `fix`, and `fmt` rewrites them. Decision rule for each foreign form found in the bench
(section 6):

| The foreign form... | Action |
|---|---|
| has exactly one meaning in Yukon, and it is what the writer meant | **Accept** with warning W-code + fix; `fmt` normalizes. |
| has a different meaning in Yukon, or several | **Error** with exact fix (E112 style). Never guess silently. |
| is rare (< ~1% of first drafts) | Error with fix; don't grow the grammar. |

Candidates from the current `SPEC.md`, all very likely first-draft forms:

- Trailing `:` on `if/elif/else/while/for/fn/test` lines → accept, strip.
- `return` → accept as `ret` (or, simpler, make `return` canonical: `DESIGN-2.0.md` already
  uses `return`, `SPEC.md` uses `ret`; `ret` saves zero tokens in most tokenizers and is a pure
  novelty cost).
- `def name(...)` → error with fix `fn name(...)` (one keyword, cheap to learn; could also accept).
- `print(x)` → accept as `say x` *if* the built-in set stays free of a `print` name.
- `True/False/None` → accept or fix to `true/false/nothing` (unambiguous).
- `&&`, `||`, `!x` → fix to `and`, `or`, `not x`.
- `else if` → fix to `elif`.
- `x = 1` for a new name → E109 already; make the fix "insert `var `" (fix is exact).
- `for i in range(n)` already works (`range(a, b)` exists); make `range(n)` (one argument) valid
  too, since it has one obvious meaning.

### Rule 2: Same look ⇒ same meaning. Different meaning ⇒ different look, or a loud error.

This comes from [9] and failure class 3. Current `SPEC.md` has several look-alike traps against
Python, which is the language models think in [11][12] and the language the bench reference
solutions (`ref.py`) are written in:

| `SPEC.md` today | Python | Risk | Recommendation |
|---|---|---|---|
| `7 / 2` is `3` (truncates) | `3.5` | silent wrong output | `/` always gives float; add `//` for floor division (matches `bug-patterns.md`). Or: int `/` int is an error with fix `//` or `float(a) / b`. |
| `%` keeps the sign of the left side | sign of the right side | silent for negatives | Use floor modulo (Python), or error on negative operands with a fix. |
| `round` half away from zero | half to even | silent `.5` cases | Keep, but list it in the "not Python" table; or rename to make the difference visible. |
| `sort(xs)` returns a new list | `xs.sort()` sorts in place | a bare `sort(xs)` line silently does nothing | Error "result of `sort` is not used" with fix `xs = sort(xs)`. Same for `reverse`, `replace`, `upper`, `trim`. |
| `ask()` trims the line | `input()` keeps leading spaces | wrong output on indented input | Do not trim, or add a non-trimming reader and use it in the spec's input idiom. |
| no truthiness (`if xs` is R207) | truthy | caught, but only at runtime | Good rule; make `check` flag it statically when the type is known, fix `if len(xs) > 0`. |
| `+` joins text with anything | TypeError | none (more permissive) | Fine: a likely mistake made valid. |

### Rule 3: Cover the library the tasks need, with Python's names where the meaning matches.

Errors move to the library once syntax is solved [1], and gaps cause hand-rolled bugs [3].
Current `SPEC.md` has no map/dictionary type, no sort-by-key and no "read all input" call, but the
bench needs them: word counts (t01), anagram groups (t06), INI flattening (t13), inventory (t22),
group totals (t23), Dijkstra (t28), topological sort (t29), multi-key sort (t39), version sort
(t18). Add:

- maps with Python-shaped literals and operations: `{"a": 1}`, `m[k]`, `m[k] = v`, `k in m`,
  `get(m, k, default)`, `keys(m)`, `items(m)` (sorted or insertion order, specified);
- `sort(xs, key_fn)` and a way to write `key_fn` inline; a tuple-like or list key for multi-key
  sorts with reverse per key;
- `lines()` / `read_all()` for stdin, so every task's input prologue is one line.

Prefer Python's names (`len`, `int`, `str`?, `split`, `join`, `upper`, `lower`, `min`, `max`,
`sum`, `abs`, `sorted`?) when the semantics are identical. Where Yukon keeps its own name
(`text`, `trim`, `starts_with`, `say`, `ask`), the unknown-name diagnostic (E105) must carry an
**alias table** of the repeat offenders [18]: `str→text`, `strip→trim`,
`startswith→starts_with`, `input→ask`, `print→say`, `append→xs += v`, `sorted→sort`,
`isdigit/isalpha→…`. Consider uniform call syntax (`s.upper()` ≡ `upper(s)`): models write
method calls by default, and it turns a whole error class into valid code.

### Rule 4: Use redundancy so the compiler can find the exact fix.

Keeping `end` *and* the 4-space indent (which `fmt` already enforces) gives two signals. When
they disagree, the parser knows where the missing `end` belongs and can emit an exact fix
instead of "block never closed at EOF" (E103). This argues for `end` + checked indentation over
indentation alone, but the bench must decide (arm L).

### Rule 5: Make each feedback round count.

- `check --json` reports **all** independent errors in one pass, each with a `fix` when exact.
- Ship `potato fix f.ptl` (apply all exact fixes). Agents then spend one round, not ten [11].
- Every runtime error names the line, the values, and the "not Python" difference when it is the
  likely cause (e.g. R205 on `xs[len(xs)]`).
- Hints are one sentence; long prose in errors is another long context [20].

### Rule 6: Keep semantics small and conventional; spend novelty only on the potato.

EsoLang-Bench [7] shows that alien semantics do not transfer. Spud, `draw potato` and the error
voice cost nothing; novel control flow, novel indexing or novel scoping cost accuracy. A
token-lean grammar (SimPy) needed training to pay off [19]; for an unseen language, familiarity
beats density.

### Optional: constrained decoding for local models

Export a grammar (`potato spec --gbnf` / `--lark`) so local runtimes can constrain syntax [16].
Constrain syntax only; [17] warns that strict output formats can hurt reasoning. Not available
for API models, so it is not a substitute for rules 1–5.

## 5. The one-page spec (`potato spec`)

Format: llms.txt-style Markdown [22]: H1 name, one-line summary as a blockquote, then short
sections. Budget ~1.5–2.5k tokens (the size that won in [1]); deeper material behind
progressive-disclosure pages (`potato spec builtins`, `potato spec errors`, `potato spec ml`),
like Svelte's small/medium/full split [23].

Order (most important first and last, because the middle of a prompt is read worst [20]):

1. **Identity line**: "Yukon reads like Python, with `end` closing blocks and `let`/`var`
   declarations." Name the nearest language once; it activates the right prior.
2. **One complete program that reads stdin and prints**, in the canonical form. Every bench task
   starts with input parsing; PyLang's input prologue alone was ~35 lines [3].
3. **Per-construct snippets**, each a 1–3 line code block, not a prose rule [3][6]: declare,
   assign, if/elif/else, while, for over range/list/map, fn, ret, list ops, map ops, sort by key,
   text formatting, test/assert.
4. **"Not Python" table**: wrong → right pairs for the 10–15 most frequent foreign forms and every
   look-alike semantic difference left after rule 2. Phrase positively ("write `x // y` for floor
   division"), not as a list of bans; some bare instructions hurt in [3].
5. **Built-ins with signatures and one-word results**, grouped (text, numbers, lists, maps, I/O).
   This is the "small compiler-checked API index" of [1]; generate it from `builtins.rs` so it
   never drifts.
6. **Tools and the diagnostic JSON shape**, with the instruction "run `potato check --json`, apply
   `fix` fields, then run".
7. **Repeat the identity line and the top 5 "not Python" rows at the end.**

Do not include: history, rationale, 1.0 syntax, easter eggs beyond one line, or alternatives.
Every code block in the spec must be a test (`potato spec --check` runs them), so the page cannot
lie. No spec snippet may solve a bench task, so the bench measures learning, not copying.

## 6. Experiment for `bench/agents`

The harness already loads tasks (`load_tasks`), runs programs against tests (`run_tests`,
`outputs_match`) and calls `potato check --json` (`potato_json`). A runner on top of it needs:
a list of *conditions*, a model adapter per agent tool, and a JSONL log.

### 6.1 Phase A: elicitation (what models write unprompted)

SPEAC's first step [4]. Give each model a 5-line description ("PotatoLang 2.0: Python-like,
blocks end with `end`, `let`/`var`, `say` prints") and 20 dev tasks. Do not give the spec.
Collect first drafts only. Run `potato check --json` on each and log:

- every error code, with the source text under the span;
- unknown names from E105 and foreign tokens from E112, each tagged with a likely origin
  (Python, JS, Rust, Lua) by a lookup table;
- the parse rate under the current grammar and under a "lenient" grammar (rule 1 candidates on).

Output: a ranked **desire-path table** (form, count, share of drafts, origin). Apply rule 1's
decision rule to the top ~20. This is the MoonBit method [15] made concrete.

### 6.2 Phase B: spec ablation (what the page should contain)

One-shot (no tools, no retries) and agent (tools, max 5 runs) modes. Arms:

| Arm | Prompt content | Tests |
|---|---|---|
| S0 | name + 5-line description only | prior / floor |
| S1 | `SPEC.md` as today | baseline |
| S2 | rules only, snippets removed | value of snippets [3] |
| S3 | snippets only, same token budget | value of rules |
| S4 | S1 + "not Python" table | priming vs help [1][3] |
| S5 | S4 at ~0.8k / ~1.5k / ~4k tokens (`LANGUAGE.md`-sized) | length [1][20] |
| S6 | S4 + EBNF grammar appendix | grammar text [5] |
| F0/F1/F2 | agent mode with diagnostics: no `fix`/`hint`; `hint` only; `hint` + `fix` (+ `potato fix`) | value of fix field |
| L | same spec, `end` dialect vs indentation dialect (implement as a front-end flag or a source rewrite to the same AST) | open question 1 |
| P | Python, same tasks, same model and agent | reference gap, as in [3] |

### 6.3 Trap probes

A small extra suite (10–15 micro-tasks, labelled `cat:trap`) where Python habits give wrong
output: negative `%`, int `/`, `.5` rounding, bare `sort(xs)`, `ask` with leading spaces, empty
list in `if`, last index, text index assignment, aliasing (`let b = a`), integer overflow. Score
each trap as "caught by check", "caught at runtime with a useful message", or "silent wrong
answer". Target: zero silent.

### 6.4 Models and sampling

Model diversity as in `DESIGN-2.0.md` §6: Claude subagents (Opus at low effort per the machine
rules, plus Sonnet and Haiku), Codex with GPT-6 Luna high, and opencode models. Temperature as
each tool defaults; 3 samples per task × arm × model.

### 6.5 Metrics (log per attempt, JSONL)

`{model, arm, task, sample, attempt, pass, tests_passed, error_codes[], foreign_forms[],
unknown_names[], fix_offered, fix_applied, tokens_in, tokens_out, wall_s, run_s}`. Report:

- first-try pass rate (all tests); pass within k runs; runs to pass;
- **gap to Python** on the same tasks (the key number: Yukon − Python, per model);
- tokens to pass (in + out), including failed tries [11];
- error mix by stage: syntax / unknown name / runtime / wrong output;
- fix acceptance: share of offered fixes that were applied, and share that led to a pass;
- silent-trap rate (6.3).

### 6.6 Statistics and hygiene

- **Dev/test split.** Tune the spec and the lenient grammar on ~20 dev tasks; report only on the
  held-out rest. Otherwise we fit the spec to the bench.
- Paired by task; report per-arm differences with a paired bootstrap over tasks (or a
  mixed-effects logistic model with task and model as random effects). With ~40–50 tasks × 3
  samples, differences under ~10 points are not reliable; say so in results.
- Freeze `potato` version and spec text per run (hash both into the log).
- Run the Python arm (`ref.py` passes already, via `verify_refs.py`) to keep task quality honest.
- Cost: Phase A ≈ 20 tasks × 5 models × 1 sample; Phase B one-shot is cheap; agent arms are
  10–100x per task [1], so run them on the arm winners only.

### 6.7 Decision rules (write them down before running)

- Accept a lenient form if it appears in ≥ 3% of Phase A drafts and passes rule 1's test.
- Ship the shortest spec arm within 2 points of the best arm.
- Keep the "not Python" table only if S4 ≥ S1 on held-out tasks for most models.
- Choose `end` vs indentation by agent-mode tokens-to-pass, then pass rate.
- Re-run Phase A after each spec change; the desire paths move once the spec exists.

## 7. Sources

1. CangjieBench: Benchmarking LLMs on a Low-Resource General-Purpose Programming Language (2026). https://arxiv.org/abs/2603.14501
2. No Resource, No Benchmarks, No Problem? Evaluating and Improving LLMs for Code Generation in No-Resource Languages (2026). https://arxiv.org/abs/2606.16827
3. Syntax Without Semantics: Teaching Large Language Models to Code in an Unseen Language (PyLang, 2026). https://arxiv.org/abs/2605.15607
4. Mora et al. Synthetic Programming Elicitation for Text-to-Code in Very Low-Resource Programming and Formal Languages. NeurIPS 2024. https://neurips.cc/virtual/2024/poster/93893
5. Wang et al. Grammar Prompting for Domain-Specific Language Generation with Large Language Models. NeurIPS 2023. https://arxiv.org/abs/2305.19234
6. Tanzer et al. A Benchmark for Learning to Translate a New Language from One Grammar Book (MTOB). ICLR 2024. https://arxiv.org/abs/2309.16575 ; Aycock et al. Can LLMs Really Learn to Translate a Low-Resource Language from One Grammar Book? https://arxiv.org/abs/2409.19151
7. Sharma, Chopra. EsoLang-Bench: Evaluating Genuine Reasoning in LLMs via Esoteric Programming Languages (2026). https://arxiv.org/abs/2603.09678
8. Cassano et al. Knowledge Transfer from High-Resource to Low-Resource Programming Languages for Code LLMs (MultiPL-T). OOPSLA 2024. https://arxiv.org/abs/2308.09895
9. Wu et al. Reasoning or Reciting? Exploring the Capabilities and Limitations of Language Models Through Counterfactual Tasks. NAACL 2024. https://arxiv.org/abs/2307.02477
10. CL-bench: A Benchmark for Context Learning (2026). https://arxiv.org/abs/2602.03587
11. Wu, Anderson, Guha. The Best Programming Language for Tokenmaxxing: An Investigation of Coding Agent Behavior Across Programming Languages (2026). https://arxiv.org/abs/2607.22807
12. Twist et al. LLMs Love Python: A Study of LLMs' Bias for Programming Languages and Libraries (2025). https://arxiv.org/abs/2503.17181
13. Deligiannis et al. RustAssistant: Using LLMs to Fix Compilation Errors in Rust Code. ICSE 2025. https://www.microsoft.com/en-us/research/publication/rustassistant-using-llms-to-fix-compilation-errors-in-rust-code/ (preprint: https://arxiv.org/abs/2308.05177)
14. Blinn et al. Statically Contextualizing Large Language Models with Typed Holes. OOPSLA 2024. https://arxiv.org/abs/2409.00921
15. MoonBit: Explore the Design of an AI-Friendly Programming Language. LLM4Code 2024. https://conf.researchr.org/details/icse-2024/llm4code-2024-papers/9/MoonBit-Explore-the-Design-of-an-AI-Friendly-Programming-Language ; https://www.moonbitlang.com/blog/moonbit-ai
16. Mündler et al. Type-Constrained Code Generation with Language Models. PLDI 2025. https://arxiv.org/abs/2504.09246
17. Tam et al. Let Me Speak Freely? A Study on the Impact of Format Restrictions on Performance of LLMs. EMNLP 2024. https://arxiv.org/abs/2408.02442
18. Spracklen et al. We Have a Package for You! A Comprehensive Analysis of Package Hallucinations by Code Generating LLMs. USENIX Security 2025. https://arxiv.org/abs/2406.10279
19. Sun et al. AI Coders Are Among Us: Rethinking Programming Language Grammar Towards Efficient Code Generation (SimPy). ISSTA 2024. https://arxiv.org/abs/2404.16333
20. Chroma. Context Rot: How Increasing Input Tokens Impacts LLM Performance (2025-07-14). https://www.trychroma.com/research/context-rot
21. Agarwal et al. Many-Shot In-Context Learning. NeurIPS 2024. https://arxiv.org/abs/2404.11018
22. Howard. The /llms.txt file (2024). https://llmstxt.org/ ; https://www.answer.ai/posts/2024-09-03-llmstxt
23. Svelte docs for LLMs (llms.txt, llms-small.txt, llms-medium.txt, llms-full.txt). https://svelte.dev/docs/llms
24. Aider: edit formats and edit errors. https://aider.chat/docs/benchmarks.html ; https://aider.chat/docs/troubleshooting/edit-errors.html
25. Zhou et al. DocPrompting: Generating Code by Retrieving the Docs. ICLR 2023. https://arxiv.org/abs/2207.05987 (background: docs help with unseen functions)

Related notes in this folder: `bug-patterns.md` (semantic bug classes and diagnostics),
`speed-and-ml.md` §4 (agent ergonomics), `ml-languages.md`.
