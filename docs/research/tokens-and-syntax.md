# Tokens and syntax for ptl2 "Yukon"

Research note for `DESIGN-2.0.md`, open question 1 (indentation vs `end`) and §1 (syntax).
Audience: agents only. Human readability is not a goal. Date: 2026-10-09.

## TL;DR

1. **Source-token count is a second-order cost.** In agent runs, tokens to a first passing solution
   are 600–3,200 per task, and the language changes that by 1.3–1.7x mostly through *retries and
   reasoning*, not code length ([Tokenmaxxing, arXiv 2607.22807](https://arxiv.org/abs/2607.22807)).
   A 15% shorter program saves ~20–30 tokens; one extra failed attempt costs hundreds.
   → Optimise for **first-try correctness and familiarity**, then for tokens.
2. **Python-shaped ptl2 is already 15% cheaper than Python** (o200k, 3 tasks) with no exotic syntax.
   The savings come from dropping ceremony (imports, `.item()`, `requires_grad_`, `with no_grad`,
   `range(...)`, `@dataclass`), not from shorter keywords.
3. **Indentation width is free.** A run of spaces is one token in every tokenizer tested; 2, 4 or
   tab cost the same. Each indented line costs ~1 token for its leading whitespace.
4. **`end` costs ~+8% tokens** (≈2 tokens per block), **but makes indentation errors detectable.**
   In a mutation test, pure indentation syntax silently changed meaning in 9% of one-line indent
   slips; `end` + "indent must match `end`" check gave **0% silent changes** (94% loud errors).
5. **Do not go terse/symbolic.** A K-like form is 56% fewer tokens, but array languages are badly
   served by LLMs ([Dyalog](https://www.dyalog.com/blog/category/tools/)), Unicode glyphs cost 3
   tokens each (`⍳`, `⍴`), and unfamiliar languages cause non-compiling output and retries.
6. **Expression-oriented one-liners** (`fn f(x) = ...`, method chains) give −33% without new glyphs.
   Allow them for short bodies; keep block form canonical for anything with statements.
7. **Diagnostics are the biggest single lever outside code**: a one-line diagnostic is 31 tokens vs
   95 for the long-key JSON shape in §5 of the design, and 86 for a Python traceback.

## 1. What the literature says

| Topic | Finding | Source |
|---|---|---|
| Token cost per language (Rosetta Code, GPT-4 tokenizer) | 2.6x spread; C worst, Clojure ~109 tok/task, J ~70, APL ~110 (glyphs split into multiple tokens). Dynamic + inferred languages win; type declarations cost. | [Alderson](https://martinalderson.com/posts/which-programming-languages-are-most-token-efficient/) |
| Token cost in *agent* runs | vs Python, same problems: Java 0.85–1.34x, Rust 1.07–1.57x, OCaml 1.28–1.69x (5 models). Median tokens to first pass: GPT-5.5 Python 601 / OCaml 910; Sonnet 4.6 Python 878 / OCaml 1,484. Agents produce non-compiling code in unfamiliar languages and "prototype in Python". | [arXiv 2607.22807](https://arxiv.org/html/2607.22807) |
| AI-oriented grammar (SimPy) | Python grammar with formatting/readability tokens dropped, same AST: −13.5% tokens (CodeLlama), −10.4% (GPT-4); accuracy kept or improved after training. | [arXiv 2404.16333](https://arxiv.org/abs/2404.16333) |
| Token Sugar | 799 mined shorthand patterns: up to −15.1% source tokens, −11.2% generated, near-identical Pass@1 (needs training). | [arXiv 2512.08266](https://arxiv.org/abs/2512.08266) |
| Formatting removal | Stripping whitespace/indent/newlines: −24.5% input tokens, no accuracy loss on FIM completion (Java, C++, C#, Python), 10 LLMs. Not tested on complex reasoning. | [arXiv 2508.13666](https://arxiv.org/abs/2508.13666) |
| Array languages + LLMs | APL performance "poor" until late-2024 models; still "far behind" mainstream languages; right-to-left order and array model are hard. | [Dyalog blog](https://www.dyalog.com/blog/category/tools/) |
| Low-resource languages | Code LLMs are strong on Python/JS/Java and weak on OCaml/Racket; small fine-tunes can double pass@1. | [MultiPL-T, arXiv 2308.09895](https://arxiv.org/pdf/2308.09895) |
| Learning a language in context | Models write esolangs from docs + examples but well below mainstream accuracy (Pyth 16.7% → 30.8% with verified examples; Minipy HumanEval 51% → 65%). Python-like Minipy does far better than terse Pyth. | [NeurIPS 2025 EsoEval](https://neurips.cc/virtual/2025/131647) |
| Names | Removing meaningful identifiers severely degrades intent-level tasks and even execution-reasoning tasks. | [arXiv 2510.03178](https://arxiv.org/pdf/2510.03178.pdf) |
| Edit failures | `str_replace` is the most failing agent tool (~13% error rate; 77% "old_string not found"). Whitespace/indent mismatch is a known cause; fuzzy indent matching silently corrupts Python files. | [Sweep](https://blog.sweep.dev/posts/jetbrains-coding-agent), [edit-o-matic](https://pi.dev/packages/edit-o-matic), [arXiv 2609.11957](https://arxiv.org/pdf/2609.11957) |
| Edit formats | Rigid unified diffs cut "lazy" edits 3x vs search/replace for GPT-4 Turbo (20% → 61%). | [Aider](https://aider.chat/docs/unified-diffs.html) |
| o200k pretokenizer | Digits are chunked as `\p{N}{1,3}`; a space before a number becomes its own token. | [tiktoken mirror via search](https://metehan.ai/blog/reverse-engineering-the-gpt-5-tokenizer-aeo-geo/) |
| Claude tokenizer | Not public. Opus 4.7's new tokenizer uses ~1.0–1.35x (Anthropic) / ~1.45x (measured, code) more tokens than 4.6. | [Simon Willison](https://simonwillison.net/2026/Apr/20/claude-token-counts/) |

Reading: the two "drop formatting" papers show models *tolerate* compact code, but both rely on
heavy training data (Python/Java) or fine-tuning. ptl2 has no training data, so every rule must be
guessable from Python/Rust/Ruby priors plus `potato spec`.

## 2. Measurements (own)

Setup: `/tmp/tokvenv` (uv), `tiktoken` 0.x + HF `tokenizers`. Tokenizers: **o200k** (GPT-4o/5),
cl100k (GPT-4), Llama 3, Qwen2.5-Coder, DeepSeek-V3, and `Xenova/claude-tokenizer` (the *legacy*
Claude 1/2 tokenizer; current Claude tokenizers are not public, so treat that column as a proxy).
Scripts and snippets: `/tmp/tokwork/` (`count.py`, `split.py`, `diag.py`, `drift.py`,
`drift_end.py`, `s/*`). Three tasks, written equivalently in each style:

- **t1** fizzbuzz + top-10 word count (loops, branches, maps, lambda)
- **t2** record type, typed functions, error raise + catch, file I/O
- **t3** softmax-regression training loop with autodiff (Python uses PyTorch)

Variants: `ptl-indent` = DESIGN-2.0 §1 style; `ptl-end` = same plus `end`; `ptl-end0` / `brace0` =
closers with **no** indentation; `ptl-expr` = expression-oriented (`fn f(x) = ...`, chains,
`match`); `terse` = K-like ASCII.

### 2.1 Totals over the 3 tasks

| variant | o200k | cl100k | llama3 | qwen2.5 | dsv3 | claude-legacy | o200k vs Python |
|---|---|---|---|---|---|---|---|
| Python (4 sp) | 447 | 443 | 443 | 457 | 476 | 486 | 0% |
| Python (2 sp) | 447 | 443 | 443 | 457 | 476 | 486 | 0% |
| ptl-indent (4 sp) | 382 | 381 | 381 | 395 | 396 | 402 | **−15%** |
| ptl-indent (2 sp) | 382 | 381 | 381 | 395 | 396 | 402 | −15% |
| ptl-indent (tab) | 376 | 375 | 375 | 389 | 392 | 429 | −16% |
| ptl-end (2 or 4 sp) | 412 | 411 | 411 | 425 | 425 | 426 | **−8%** |
| ptl-end, no indent | 379 | 378 | 378 | 392 | 393 | 426 | −15% |
| ptl-brace (2 sp) | 398 | 397 | 397 | 411 | 411 | 435 | −11% |
| ptl-brace, no indent | 375 | 374 | 374 | 388 | 389 | 435 | −16% |
| ptl-expr | 299 | 298 | 298 | 311 | 316 | 334 | **−33%** |
| terse (K-like) | 197 | 197 | 197 | 216 | 206 | 208 | −56% |

Per task (o200k vs Python): t1 fizzbuzz: indent −1%, end +10%, expr −35%. t2 records/errors:
indent −17%, end −10%. t3 tensors: indent −22%, end −18%, expr −28%. The tensor task saves the most
because ptl2 removes library ceremony, not because of block syntax.

All six tokenizers agree within ~5% on ranking. The legacy Claude tokenizer is the outlier: it
merges `\n` + indent into one token and penalises tabs (+7%), so **use spaces, not tabs**.

### 2.2 How pieces split (o200k; others nearly identical)

| piece | tokens | note |
|---|---|---|
| ` ->` ` =>` ` :=` ` <-` ` \|>` ` @` ` **` ` //` ` ..` ` ==` ` !=` ` &&` | 1 each | all common ASCII operators are 1 token with leading space |
| `..=` `..<` | 2 | avoid; use one `..` (end-exclusive) only |
| ` ⍳` ` ⍴` | 3 each | APL glyphs: worse than a word |
| ` ←` ` →` ` λ` ` ≤` | 1 (3 in legacy Claude) | not worth the input risk |
| `fn func def let var mut return elif else say print tensor grad reshape repeat nothing text` | 1 each | every short English keyword is 1 token |
| ` f32` ` randn` ` onehot` ` argmax` ` cross_entropy` | 2 each | ` cross_entropy` is 4 in DeepSeek-V3 |
| `word_counts` / `wordCounts` | 2 / 2 | snake vs camel: same cost |
| `\n` + any indent | 2 | width-independent (3/7/11 spaces are each 1 token) |
| `\nend` | 2 | ≈ cost of one `end` line |
| `}\n` | 1 | a brace merges with the newline |
| `i % 15 == 0` vs `i%15==0` | 7 vs 5 | a space before a digit is its own token |
| `range(1, n + 1)` vs `1..n+1` | 9 vs 5 | ranges are a real win |
| `print(f"…{loss.item():.4f}")` vs `say "…{loss(w):.4}"` | 16 vs 14 | interpolation in plain strings |
| `list[int]` / `map[text, int]` | 3 / 5 | generics are cheap |

### 2.3 Indentation vs `end`: robustness (mutation test)

Synthetic test on the same snippets: apply every one-line slip an editing agent makes, parse, and
compare the block tree to the original. "Silent" = parses but means something else.

| syntax | mutations | same meaning | loud error | **silent change** |
|---|---|---|---|---|
| indentation only (Python-style), ±1 level on one line | 66 | 0% | 91% | **9%** |
| `end` only, indentation ignored (delete/move one `end`, or indent slip) | 102 | 78% | 12% | **10%** |
| `end` **and** indentation must agree (checker error on mismatch) | 102 | 6% | 94% | **0%** |

Typical silent case for indentation: the last statement of a loop body is dedented and moves out of
the loop (`return` after `for`). Typical silent case for `end` only: an `end` moved one line up.
Redundant structure (closer + checked indent) turns both into loud errors with an exact location,
which an agent can fix from the diagnostic's `fix` patch in one round.

## 3. Recommendations for ptl2 (with numbers)

1. **Blocks: indentation + `end`, both checked** (answer to open question 1).
   Cost: +30 tokens over 3 programs (+8% of source). Benefit: 0% silent structural edits vs 9%,
   and every `str_replace` hunk has an unambiguous closing anchor. Mismatch error: `E_INDENT`
   with a fix patch that re-indents the block. `potato fmt` always emits both.
   - Use the word `end` (1 token, known from Ruby/Lua/Julia), not `}` (training priors mix braces
     with `;` and C semantics) and not `endfn`/`endif` (2 tokens, more to get wrong).
   - Cheaper alternative if the benchmark (§6) shows no edit-error difference: plain indentation
     (−15% vs Python). Make this a benchmark arm, not an opinion.
2. **Indent = 2 spaces, never tabs.** Token-neutral in o200k/Llama/Qwen/DeepSeek, saves bytes and
   context-window characters, tabs cost +7% in the legacy Claude tokenizer and break edit matching.
3. **One-line forms for short bodies:** `fn area(w: float, h: float) -> float = w * h` and
   `if x > 3: say "big"` (no `end` needed on one line). This is where the −33% of `ptl-expr` comes
   from; keep only these two forms so there is still "one way" per shape (formatter picks by length:
   body is one expression → one-line form).
4. **Keep ASCII, Python-familiar operators;** no Unicode glyphs, no K/J/APL-style verbs.
   Terse saves 56% of a ~150-token program (~80 tokens), but one extra attempt costs 600–1,500.
5. **One range operator `a..b`** (end-exclusive, 1 token), step via `(a..b).step(k)`. No `..=`/`..<`.
6. **Keywords: short common English words, 1 token each:** `fn let var if elif else for in while
   return try catch fail test assert say end`. Keep `say` (1 token, fine) only if `print` is also
   rejected with a fix-it diagnostic; models will write `print` first.
7. **Built-in names: full lowercase words or established ML names** (`softmax`, `reshape`,
   `argmax`, `cross_entropy`, `onehot`); copy NumPy/PyTorch spelling so priors work. Do not invent
   short names (`xent`, `mmu`) to save 1 token; name obfuscation measurably hurts models.
8. **Kill ML ceremony in the language, not the syntax:** no imports for core tensor ops,
   `grad(f, w)` instead of `requires_grad_/backward/zero_`, plain `float` from scalar tensors.
   This alone gave −22% on the tensor task.
9. **Formatter spacing: keep normal `a + 1` spacing.** Dropping the space before number literals
   saves only 4.7% and creates an off-distribution style that models will not reproduce, so the
   canonical form would churn on every edit.
10. **Diagnostics for agents: one line by default, JSON on `--json` with short keys.**

| format (same type error) | o200k tokens |
|---|---|
| Python traceback | 86 |
| Rust-style text with caret | 60 |
| JSON, long keys + nested spans (DESIGN-2.0 §5 shape) | 95 |
| JSON, `"span":"12:22-12:27"`, `msg`, `fix.new` | 52 |
| one line: `train.ptl:12:22-27 E0308 expected tensor, found list[float]; fix 12:26-27 => tensor(w)` | **31** |

   Use string spans `"L:C-L:C"` in JSON (−45% vs nested objects). Error codes as readable
   slugs (`type_mismatch`) cost the same as `E0308` and carry meaning; prefer slugs.
11. **Spec budget.** Spend the <2,500-token `potato spec` on examples, not prose: every rule that differs from Python needs an example in the spec, because in-context learning
   of non-Python shapes is where esolang accuracy drops (Pyth 17% vs Minipy 51%).

## 4. Caveats

- Snippets are hand-written by one author and small (3 tasks, ~400 tokens each style). Use them for
  direction, not exact percentages. The §6 benchmark should re-measure on ~50 tasks.
- The Claude column uses a legacy public tokenizer. Use Anthropic's token-counting API for
  real Claude numbers before final decisions.
- The mutation test is synthetic (one-line slips, simple block grammar). It measures detectability,
  not how often agents make each slip.
- Recommended benchmark arms: (a) indentation only, (b) indentation + checked `end`,
  (c) (b) + one-line forms. Measure first-try pass, attempts, total session tokens, edit failures.
