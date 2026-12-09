# ptl2 Yukon: what makes LLM-written code correct

Scope: empirical evidence on why LLM-generated code fails and what raises its correctness, turned
into design rules for `DESIGN-2.0.md` / `SPEC.md`. Rules first, then an audit of the current spec,
then evidence with links. Numbers come from specific models, benchmarks and dates; treat them as
direction and rough size, not as predictions for ptl. Research date: 2026-10-09.

## 1. Design rules

Each rule cites evidence items `[E#]` from section 3.

**R1. The tool loop is the biggest lever; design the language around it.** First-try generation in
a language the model has barely seen is poor; with a checker/interpreter in the loop it is good.
GPT-5 on Cangjie: 4.3% direct, 53.8% with a 2k-token grammar in the prompt, 77.6% as a CLI agent
[E14]. Interpreter feedback gives 2–3x on esoteric languages where few-shot prompting gives nothing
[E15]. Compiler loops fix 74% of real Rust compile errors [E9] and lift C compile rates by 5–79 pp
[E10]. So: `check` must be fast (milliseconds, no build step), deterministic, and cover as much as
possible statically; `run`/`test` must be cheap to call in a loop. Design choices that make the
checker stronger beat choices that make first-try prose prettier.

**R2. Feedback quality is the bottleneck of the loop; make every diagnostic a good one.** Self-repair
gains are limited by the quality of the feedback, not by the number of attempts [E8]. Compiler
messages roughly double repair accuracy over no messages [E11]; models handle single, simple errors
and struggle when one message mixes several [E10]. Runtime values of intermediate variables help
(+up to 9.8%) [E12]. Concretely:
- One root cause per diagnostic. Suppress cascades (one missing `end` must not make 40 errors);
  report all *independent* errors in one pass.
- Say expected vs. found, with the actual types/values ("`len` wants text or list, got int `5`").
- Quote the offending source text in the message; never rely on line numbers alone (models are bad
  at line numbers [E21]). The `fix` must apply as a span replacement and re-check clean.
- Runtime errors and failed `assert`s print both operand values and the local variables of the
  failing frame (LDB-style), plus the call chain with spans.
- Keep messages short and stable; the friendly voice may wrap them, but the code/span/expected/found
  fields carry the meaning.

**R3. Never give a familiar token a different meaning.** This is the strongest negative result for a
new language. When familiar keywords/operators keep their spelling but change meaning, accuracy
collapses (o3-mini 100% → 41%, DS-Llama-70B 88% → 2%), even with the formal rules in the prompt;
novel symbols hurt much less [E16]. Models default to Python and to similar languages when unsure
[E17], and in a new language they write Python constructs line by line [E14][E18]. Rule: a construct
that looks like Python must behave like Python. If ptl semantics differ, the spelling must differ
visibly (or the familiar form must be a check error with a fix). Unfamiliar-but-new spellings
(`fn`, `end`) are cheap; familiar-but-changed ones are expensive.

**R4. Spend unfamiliarity only where it buys something; otherwise use the spelling models already
emit.** Every unfamiliar keyword is a guaranteed first-try error class (Cangjie: direct pass@1 ≈
compile rate, failures are mostly syntax borrowed from Python/Java [E14]; PyLang: frontier models
keep writing `for` loops the language lacks [E18]). Prefer `print`, `return`, `def`/`fn`, method
names and argument orders that match Python where the semantics match. Where ptl deliberately
differs (`end`, `let`/`var`), back it with R5.

**R5. Recognise the "Python reflex" and auto-fix it.** Models *will* write `print(x)`, `return`,
`True`/`None`, `f"..."`, `xs.append(v)`, `t.upper()`, `len(xs) - 1` loops, `def`, `:` after `if`,
`for i in range(n)`, `elif` / `else if`, `&&`, `!=`/`<>`, `//` comments. The checker must map each
common foreign form to a specific code with a machine-applicable `fix` (E112 is the right hook;
extend it into a table, measured from benchmark transcripts). `potato fix` applies them. This turns
the most frequent first-try failure into a one-step repair.

**R6. Put examples, not prose, in `potato spec`.** In unseen languages, concrete idiom snippets were
the most effective prompt component (+24 pp for Sonnet 4.5); rules alone sometimes hurt [E18].
Grammar-book studies find gains come from examples, not explanations [E19]. A ~2.1k-token rule
sheet still lifted Cangjie from 4.3% to 53.8% [E14], and grammar prompting helps DSLs [E20]. So the
< 2,500-token spec should be mostly runnable code: one example per construct, plus a short idiom
cookbook (read input, parse numbers, build text, sort by key, count with a map, read a file/CSV,
write a test). Every example in the spec must be tested in CI.

**R7. One canonical form per operation; name intermediate state.** Anka (a DSL with one form per
operation, named intermediate results, explicit steps) reached 99.9% parse success with zero
training exposure and beat Python by 40 pp on multi-step tasks; Python failures were shadowing
(42%), sequencing (31%) and chaining confusion (27%) [E22]. Keep principle 1, remove remaining
duplicates (see the audit), and consider forbidding shadowing (E108 already blocks a name made twice).

**R8. Check everything checkable, even in untyped code.** 94% of LLM compile errors in TypeScript
are type-check failures, only ~6% syntax [E5]; type-constrained decoding halves compile errors and
adds 3.5–4.5% relative functional correctness [E5]. Types caught 15% of real shipped JS bugs [E6].
But type *annotations* barely change first-try pass@1 [E1]; their value is moving errors from
runtime/tests to the checker. Rule: "untyped" must not mean "unchecked". Infer local types and
flag unknown names, wrong arity, unknown functions/fields, impossible operations (`text + int`),
and wrong argument types for builtins without any annotation. Annotations then add precision at
boundaries (precise types beat `any` by ~2.5% [E1]).

**R9. A small, closed, discoverable standard library kills hallucinated APIs.** Hallucinated or
undefined identifiers are the top static error class [E1], API misuse is the top runtime class
(TypeError ~50%, ValueError ~27%, AttributeError ~21% of it) [E3], GPT-4o gets only 38.6% of
low-frequency API calls valid [E24], and 5–22% of suggested packages do not exist [E25]. Rule: one
flat builtin namespace listed with signatures in `potato spec`; no package registry in 2.0; names
and argument orders copied from Python where a Python twin exists; unknown name → "did you mean"
plus the spec line of the nearest builtin.

**R10. Make edge cases loud.** Most failures are functional, not syntactic: missed corner cases are
~54% of logic errors on HumanEval+ [E3]; condition errors and "wrong logical direction" lead the
semantic categories [E4]; ~34% of the PyLang gap was right algorithm, wrong details such as
off-by-one [E18]; string indexing is a top source of code-reasoning errors [E26]. The language can
help by never failing silently: checked overflow (already), out-of-range index is an error (already
R205), division by zero is an error, no implicit coercion except documented ones, `nothing` must not
flow into arithmetic or indexing. Provide high-level operations so index arithmetic is rare
(`enumerate`, `zip`, `chars`, `last`, slices, `sort` with `key`).

**R11. Make tests first-class and cheap.** Tests in the prompt raised GPT-4 MBPP pass@1 from 67% to
78% (one test) and 81% (all) [E13]. `test` blocks in the same file, `potato test --json`, and
assertion failures with values (R2) let agents write tests first and use them as the loop signal.
Consider `potato test` reporting which test bodies ran no `assert` (models write empty tests).

**R12. Keep the grammar context-free and publishable for constrained decoding.** Grammar-guided
decoding removes ~96% of syntax errors with simplified Python/Go grammars [E27]; syntax-constrained
generation was the best accuracy/cost trade-off on Cangjie [E14]; on-the-fly compiler feedback
during decoding beats post-hoc feedback for Rust [E28]. Ship the grammar as Lark/GBNF so local and
small models can use it, and a "what is in scope / what type fits here" query (typed holes,
ChatLSP-style [E29]) through `potato mcp`. Do not require constrained decoding: frontier models make
few syntax errors [E5], and hard format constraints can hurt reasoning and distort the model's
distribution [E30][E31].

**R13. Edit robustness matters as much as write correctness.** Agents edit by search/replace;
whitespace mismatches and line-number errors are common edit failures [E21][E32]. `end` blocks
(decided) remove the indentation-changes-meaning class; additionally, `fmt` should be idempotent
and canonical (fixed indent, no tabs), the parser should not care about indentation, and
diagnostics should quote text rather than only cite columns.

**R14. Tokens: be brief, but never trade familiarity for tokens.** An AI-oriented Python grammar cut
tokens 10–13.5% without losing accuracy [E33]; solutions vary ~2.6x in tokens across languages [E34].
But the big losses come from unfamiliarity (R3/R4), not from length. Use plain ASCII words that are
single tokens; avoid symbol-heavy syntax (APL glyphs cost several tokens each [E34]).

**R15. Label the language explicitly everywhere.** Explicit language keywords are the most effective
fix for language confusion [E17]; Racket's `#lang` header made Codex emit Markdown [E1]. The spec
and all docs should use ```` ```ptl ```` fences and say "PotatoLang (ptl), not Python" once at the
top. Note: a ptl file whose first line is `# comment` looks like a Markdown heading; prefer
examples that start with code.

**R16. Benchmark the way the evidence says it matters.** Expect a cold start like other
low-resource languages (base StarCoderBase-15B: Python 30.6%, Lua 26.6%, Julia 21.1%, Racket 11.8%,
OCaml 6.9% [E2]). Measure three settings per task: spec-only first try, spec + `check` loop, and
full agent (`check`/`run`/`test` tools). Use held-out tests, several model families and at least
one small/quantized model (quantization amplifies language confusion [E17]). Log every first-try
diagnostic code: the frequency table drives R5 and the spec examples (R6). Ablate: spec examples
vs. rules, `fix` field on/off, values-in-asserts on/off.

## 2. Audit of the current SPEC.md against the rules

| Item in SPEC.md | Rule | Risk | Suggestion |
|---|---|---|---|
| `7 / 2` is `3` (ints stay ints) | R3 | High: Python 3 gives `3.5`; models will assume it. Silent wrong numbers. | `/` always gives float (Python). Integer division gets its own spelling (e.g. `div(a, b)`), or `int / int` is a check error with a fix. |
| `ret` | R4 | Medium: every model writes `return`. | Use `return` (also one token). |
| `say` | R4 | Medium: models write `print(...)`. | Use `print` (keep `say` flavour in docs/voice), or at least an E112 fix. |
| Builtins as functions (`upper(t)`, `split(t)`) | R5 | Medium: models write `t.upper()`, `xs.append(v)`. | Either accept `x.f(args)` as `f(x, args)` with `fmt` canonicalising, or E112 fix for each method form. |
| `"Hi {name}"` interpolation in every string | R3/R5 | Low–medium: models write `f"..."`; literal braces (JSON text) run as code. | E112 fix for `f"`; clear error when `{...}` is not an expression; keep `\{`. |
| `0..10` and `range(a, b)` | R7/R3 | Low: two forms for one thing; `..` is inclusive in Kotlin/Ruby. | Keep one form. `range(a, b)` matches Python exactly. |
| `true`/`false`/`nothing` | R5 | Low: models write `True`/`None`. | E112 fixes (likely exist; confirm). |
| `xs[-1]`, `1 == 1.0`, `and`/`or`/`not`, shared lists | R3 | Good: same as Python. | Keep. |
| `end` blocks, `let`/`var`, E107/E108 | R7/R13 | Good. | Keep. |
| Diagnostic shape with `fix` | R2 | Good base. | Add `expected`/`found`, quoted source text, related spans, and runtime frame values. |

## 3. Evidence

### Error rates by language (low-resource effect)
- **[E1] MultiPL-E** (Cassano et al., 2022/TSE 2023). HumanEval/MBPP translated to 18+ languages.
  Codex ~46% on Python; JS, C++, Scala, TS about equal to Python; >40% also for Java, PHP, Ruby,
  Rust and Lua. Performance tracks language frequency, with exceptions (Lua high for its size).
  Type annotations had no significant overall effect; replacing precise TS types with `any` cost
  ~2.5%. Most common static error: undefined identifiers (out-of-scope functions, Python keywords,
  un-imported library calls). Non-human errors include code in the wrong language and, for Racket,
  Markdown output (the `#lang` line resembles a heading). Keeping doctests in prompts mattered.
  [arXiv 2208.08227](https://arxiv.org/abs/2208.08227), [ar5iv](https://ar5iv.labs.arxiv.org/html/2208.08227)
- **[E2] MultiPL-T** (Cassano et al., OOPSLA 2024). Base MultiPL-E pass@1, StarCoderBase-15B:
  Python 30.6, Lua 26.6, Julia 21.1, Racket 11.8, R 10.2, OCaml 6.9; CodeLlama-70B: Lua 41.7,
  Julia 41.9, R 23.0, OCaml 23.2, Racket 21.9. Training data: ~64 GB Python vs ~1 GB OCaml,
  ~0.5 GB Racket. Fine-tuning on ~40k validated translations roughly doubles Racket/OCaml.
  [arXiv 2308.09895](https://arxiv.org/abs/2308.09895)
- Related: AutoCodeBench (20 languages; SOTA models struggle most on low-resource languages)
  [arXiv 2508.09101](https://arxiv.org/abs/2508.09101); McEval (40 languages)
  [arXiv 2406.07436](https://arxiv.org/abs/2406.07436); SWE-PolyBench (Python 9–16 pp above other
  languages for agents) [summary](https://codex.danielvaughan.com/2026/06/24/swe-polybench-multi-language-benchmark-codex-cli-polyglot-performance-gap-agents-md-language-strategy/);
  Python/TS 81%, Rust 62% for Claude 3.5 Sonnet in a small practitioner test
  [Terhechte](https://terhech.de/posts/2025-01-31-llms-vs-programming-languages.html).

### LLM bug categories
- **[E3] "What's Wrong with Your Code Generated by LLMs?"** (Wang et al., 2024; Sci. China 2025).
  Taxonomy: syntax (rarest), runtime (API misuse: TypeError ~50%, ValueError ~27%,
  AttributeError ~21%; missing definitions; boundary checks), functional (most common; missed
  corner cases ~54% on HumanEval+, ~30% on MBPP+). Self-critique with bug category + compiler
  feedback: +29.2% pass rate over two rounds.
  [arXiv 2407.06153](https://arxiv.org/html/2407.06153v1)
- **[E4] "Where Do LLMs Fail When Generating Code?"** (2024). 557 failures, 6 models: most common
  semantic errors are wrong logical direction and incorrect condition; missing/incorrect code
  blocks >40% of syntactic errors; GPT-3.5 still hallucinated method calls.
  [arXiv 2406.08731](https://arxiv.org/abs/2406.08731)
- Also: Tambon et al., 10 bug patterns incl. hallucinated objects, wrong attributes, missing corner
  cases [summary](https://www.themoonlight.io/en/review/bugs-in-large-language-models-generated-code-an-empirical-study);
  "A Deep Dive into LLM Code Generation Mistakes" (17 non-syntactic types)
  [arXiv 2411.01414](https://arxiv.org/abs/2411.01414); hallucinations in repo-level code
  [arXiv 2409.20550](https://arxiv.org/abs/2409.20550); 12,837 errors from 14 LLMs, incl.
  indentation and unbalanced delimiters [arXiv 2409.00676](https://arxiv.org/abs/2409.00676).
- **[E24] API hallucination vs. frequency** (Jain et al., ICSE-SEIP 2025). GPT-4o: 38.58% valid
  low-frequency API calls; doc retrieval raises it to 47.94% but can hurt frequent APIs.
  [arXiv 2407.09726](https://arxiv.org/abs/2407.09726)
- **[E25] Package hallucination** (Spracklen et al., USENIX Security 2025). ≥5.2% (commercial) and
  21.7% (open) of recommended packages do not exist; 205,474 unique fake names.
  [arXiv 2406.10279](https://arxiv.org/abs/2406.10279)
- **[E26] CRUXEval** and trace follow-up: GPT-4 81% output prediction on 3–13-line Python; most
  errors are string indexing (inconsistent tokenisation of literals).
  [arXiv 2401.03065](https://arxiv.org/abs/2401.03065), [arXiv 2503.05703](https://arxiv.org/abs/2503.05703)

### Static types
- **[E5] Type-constrained decoding** (Mündler et al., PLDI 2025). In LLM-generated TypeScript, 94%
  of compile errors are type-check failures (~6% syntax). Type constraints cut compile errors by
  75.3% (HumanEval) / 52.1% (MBPP) on average; syntax-only constraints do much worse; functional
  correctness +3.5–4.5% relative; also helps translation and repair.
  [arXiv 2504.09246](https://arxiv.org/abs/2504.09246)
- **[E6] To Type or Not to Type** (Gao et al., ICSE 2017). Flow/TypeScript detect 15% of public
  JS bugs that survived review and tests (a lower bound).
  [paper](https://discovery-pp.ucl.ac.uk/id/eprint/10064729), [summary](https://blog.acolyer.org/2017/09/19/to-type-or-not-to-type-quantifying-detectable-bugs-in-javascript)
- **[E7] GitHub Octoverse 2025**: TypeScript became #1 by contributors (Aug 2025); GitHub ties the
  shift to agent-assisted coding and cites the 94% figure.
  [GitHub blog](https://github.blog/news-insights/octoverse/octoverse-a-new-developer-joins-github-every-second-as-ai-leads-typescript-to-1/)
- Also: Rust starts lowest but gains most from compiler feedback (detailed diagnostics)
  [PROBE, arXiv 2607.13820](https://arxiv.org/abs/2607.13820).

### Execution and compiler feedback loops
- **[E8] Is Self-Repair a Silver Bullet?** (Olausson et al., ICLR 2024). Cost-adjusted gains are
  modest and uneven; a stronger feedback model gives much bigger gains; human feedback more still.
  Diverse initial samples beat deep repair under a fixed budget.
  [arXiv 2306.09896](https://arxiv.org/abs/2306.09896)
- **Self-Debugging** (Chen et al., ICLR 2024): up to +12 pp with unit-test feedback; matches
  baselines that sample 10x more. [arXiv 2304.05128](https://arxiv.org/abs/2304.05128)
- **[E9] RustAssistant** (ICSE 2025): ~74% of real-world Rust compile errors fixed by LLM ↔ compiler
  iteration with focused edits. [arXiv 2308.05177](https://arxiv.org/abs/2308.05177)
- **[E10] LLM + gcc** (Kjellberg et al., 2026): 16 models, 699 C tasks; compile rate +5.3 to +79.4 pp
  (Qwen 3: 18.0% → 97.4%); syntax errors −75%, undefined references −87%; small models with a
  compiler sometimes beat large ones; messages with multiple errors are hard.
  [arXiv 2601.12146](https://arxiv.org/abs/2601.12146)
- **[E11] DrRepair** (Yasunaga & Liang, 2020): repair accuracy 34% → 62.5% when compiler messages
  are used. [Stanford AI blog](https://ai.stanford.edu/blog/DrRepair)
- **[E12] LDB** (Zhong et al., ACL Findings 2024): runtime block-level variable values, up to +9.8%
  across HumanEval/MBPP/TransCoder. [arXiv 2402.16906](https://arxiv.org/abs/2402.16906)
- **[E13] TiCoder** (2024): GPT-4 MBPP pass@1 67.1% → 78.3% with one test in the prompt, 80.9% with
  all. [arXiv 2404.10100](https://arxiv.org/abs/2404.10100)
- Counterpoint for humans only: LLM-rewritten error messages did not speed up novice fixes
  [arXiv 2409.18661](https://arxiv.org/abs/2409.18661).

### New languages and DSLs in context
- **[E14] CangjieBench** (2026). Low-resource language, 248 tasks. GPT-5: direct 4.3%, RAG 26–31%,
  syntax-constrained prompt (~2,146-token expert grammar rules) 53.8%, Codex CLI agent 77.6%.
  Direct pass@1 ≈ compile rate; models borrow Python/Java syntax. Translating from Python scores
  lower than writing from text (53.8% → 38.1%): imitation of Python idioms.
  [arXiv 2603.14501](https://arxiv.org/abs/2603.14501)
- **[E15] EsoLang-Bench** (ICLR 2026). Models at 85–95% on standard benchmarks score 0–11% on
  esoteric languages; few-shot ≈ zero-shot (p = 0.505); interpreter feedback loops give 2–3x.
  [arXiv 2603.09678](https://arxiv.org/abs/2603.09678)
- **[E16] LLMs Lean on Priors, Not Semantics** (PLSemanticsBench, 2025/26). Swapped meanings of
  familiar keywords/operators: o3-mini 100% → 41%, DS-Llama-70B 88% → 2%, Gemini-2.5-pro 69% → 26%
  on complex programs; novel symbols hurt much less; CoT does not fix it.
  [arXiv 2510.03415](https://arxiv.org/abs/2510.03415)
- **[E17] Programming Language Confusion** (2025/26). 10 LLMs, 16 languages: strong default to
  Python, shifts between similar languages; explicit language keywords are the best mitigation;
  quantization amplifies confusion. [arXiv 2503.13620](https://arxiv.org/abs/2503.13620)
- **[E18] Syntax Without Semantics (PyLang)** (2026). Unseen C-like language; Sonnet 4.5 58% vs 88%
  in Python even with spec + snippets; idiom snippets +24 pp, rules alone sometimes hurt; Python
  constructs leak in; same algorithm in ~80% of cases, so the bottleneck is implementation fidelity.
  [arXiv 2605.15607](https://arxiv.org/abs/2605.15607)
- **[E19] Grammar books for unseen natural languages**: nearly all gains come from parallel
  examples, not grammar explanations. [arXiv 2409.19151](https://arxiv.org/abs/2409.19151)
- **[E20] Grammar Prompting** (Wang et al., NeurIPS 2023): predict a minimal BNF, then the program;
  competitive on DSLs (SMCalFlow, PDDL, SMILES). [arXiv 2305.19234](https://arxiv.org/abs/2305.19234)
- **[E22] Anka** (2025). One canonical form per operation, named intermediates (INTO), STEP
  blocks, verbose keywords; ~100-line guide in prompt. Claude 3.5 Haiku: 99.9% parse, 95.8% vs
  91.2% (Python); multi-step 100% vs 60%. Single domain, authors built the benchmark.
  [arXiv 2512.23214](https://arxiv.org/abs/2512.23214)
- Also: esoteric ICL with self-scaffolded examples (Pyth 16.7% → 30.8%)
  [NeurIPS 2025](https://neurips.cc/virtual/2025/131647); RAR retrieval of examples + grammar for
  low-resource languages [EMNLP 2024](https://preview.aclanthology.org/setup/2024.emnlp-main.1199);
  Quasar, a language for LLM code actions [arXiv 2506.12202](https://arxiv.org/abs/2506.12202);
  survey of low-resource/DSL code generation [arXiv 2410.03981](https://arxiv.org/abs/2410.03981).

### Grammar- and type-constrained decoding
- **[E27] SynCode** (2024): grammar masks remove 96.07% of syntax errors (simplified Python/Go
  grammars); all JSON syntax errors. [arXiv 2403.01632](https://arxiv.org/abs/2403.01632)
- **Synchromesh** (ICLR 2022): constrained semantic decoding (syntax, scope, types) prevents
  parse/type/runtime errors in SQL, Vega-Lite, SMCalFlow. [arXiv 2201.11227](https://arxiv.org/abs/2201.11227)
- **[E28] Generative Compilation** (2026): compiler checks on partial Rust programs during
  decoding beat post-hoc feedback; fewer error cascades. [arXiv 2607.13921](https://arxiv.org/abs/2607.13921)
- **[E29] Typed holes / ChatLSP** (Blinn et al., OOPSLA 2024): give the model the expected type and
  typing context of a hole from the language server; iterate with static errors.
  [arXiv 2409.00921](https://arxiv.org/abs/2409.00921)
- **[E30] Let Me Speak Freely?** (EMNLP 2024 Industry): strict format constraints (JSON mode)
  reduce reasoning accuracy. [arXiv 2408.02442](https://arxiv.org/abs/2408.02442)
- **[E31] Grammar-Aligned Decoding** (NeurIPS 2024): greedy grammar masking distorts the model's
  distribution. [arXiv 2405.21047](https://arxiv.org/abs/2405.21047)

### Editing, verification and tokens
- **[E21] Aider unified diffs**: diff format cut "lazy" edits 3x for GPT-4 Turbo (20% → 61%);
  "GPT is terrible at working with source code line numbers".
  [aider.chat](https://aider.chat/docs/unified-diffs.html), [benchmarks](https://aider.chat/docs/benchmarks.html)
- **[E32] Edit-format stability** (2025): edit formats give similar single-turn correctness; whole
  file is most stable over turns; diff formats can loop on failed applies.
  [arXiv 2510.13859](https://arxiv.org/abs/2510.13859)
- **Vericoding** (2025): formally verified synthesis succeeds 82.2% in Dafny vs 44.2% Verus vs
  26.8% Lean, i.e. language design and familiarity move success a lot even with a verifier.
  [arXiv 2509.22908](https://arxiv.org/abs/2509.22908)
- **[E33] AI-oriented grammar (SimPy)**: 13.5% (CodeLlama) / 10.4% (GPT-4) fewer tokens, same or
  better accuracy. [arXiv 2404.16333](https://arxiv.org/abs/2404.16333)
- **[E34] Token efficiency by language** (Alderson, 2026): ~2.6x spread on Rosetta Code; APL glyphs
  tokenise badly. [post](https://martinalderson.com/posts/which-programming-languages-are-most-token-efficient/)

## 4. Gaps and caveats

- No study isolates off-by-one frequency or inclusive/exclusive range confusion for LLMs; R10's
  range advice is inference from boundary/condition categories [E3][E4][E18].
- No controlled study varies diagnostic wording while holding the repair loop fixed; R2 rests on
  presence-of-feedback and feedback-quality results [E8][E10][E11][E12].
- Many 2025–26 results are preprints, single-domain, or author-built benchmarks (Anka, PyLang).
  The ptl benchmark (R16) is the real test of every rule here.
