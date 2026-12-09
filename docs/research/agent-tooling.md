# ptl2 Yukon: the agent interface

Scope: research and a concrete spec for the agent-facing toolchain in `DESIGN-2.0.md` §5
("Agent toolchain"). It builds on what already exists in `potato_lang/src/error.rs`
(stable `E1xx`/`R2xx` codes, `{code, severity, file, span, message, hint, fix}` JSON) and keeps
it backward compatible. Claims from papers are cited; numbers are from the cited setups and are
hypotheses for ptl, not promises. Everything in §3 is a proposal to measure with the §6 benchmark.

---

## 1. What the evidence says

### 1.1 What coding agents struggle with

- **Interface, not just model.** SWE-agent (Yang et al., NeurIPS 2024) argues LMs are a new kind of
  user and need an *agent-computer interface* (ACI). Its four ACI principles: actions simple and
  easy to understand; actions compact and efficient; feedback informative but concise; guardrails
  that stop error propagation and speed recovery ([paper](https://arxiv.org/abs/2405.15793),
  [HTML](https://arxiv.org/html/2405.15793v3)).
- **SWE-agent ablations (SWE-bench Lite, full config 18.0%)**: edit without a lint guardrail 15.0
  (−3.0); no edit command 10.3 (−7.7); iterative search 12.0 vs summarized search 18.0; file viewer
  of 30 lines 14.3, 100 lines 18.0, whole file 12.7; full history 15.0 vs last-5 observations
  18.0. Search returns at most 50 hits; over the cap, it returns *no* hits and asks for a narrower
  query. Empty output is reported explicitly ("Your command ran successfully and did not produce
  any output"). Failure analysis: 52.0% of unresolved runs are incorrect or overly specific
  implementations; **23.4% are cascading failed edits** ([HTML](https://arxiv.org/html/2405.15793v3)).
- **Failed runs are long and erratic.** Across OpenHands, SWE-agent and Prometheus, failed
  trajectories are 12.6–82.5% longer with higher variance; agents find the right file 72–81% of the
  time even in failures — the problem is the *edit*, not localization
  ([Majgaonkar et al. 2025](https://arxiv.org/abs/2511.00197v1)). A 9,374-trajectory study over 19
  agents finds the model matters more than the scaffold, and names an "architectural reasoning gap"
  ([Beyond Resolution Rates, 2026](https://arxiv.org/html/2604.02547v1)).
- **Line numbers are a trap.** Aider: "LLMs are quite bad at working with source code line numbers,
  often making off-by-one errors"; it shows lint errors inside their enclosing function/class with
  tree-sitter, not as bare `file:line` ([aider linting](https://aider.chat/2024/05/22/linting.html)).
- **Feedback loops work.** Execution feedback / self-debugging gains are covered in
  `speed-and-ml.md` §4. CodeAct reports up to 20% higher success when actions are executable code
  with interpreter feedback ([CodeAct](https://arxiv.org/html/2402.01030v4)); OpenHands builds its
  main agent on it ([OpenHands agents](https://docs.all-hands.dev/usage/agents)).

### 1.2 Diagnostics agents can use

- **rustc JSON** is the best existing model for fixes: one JSON object per line, spans with
  `suggested_replacement` and `suggestion_applicability` ∈ {`MachineApplicable`, `MaybeIncorrect`,
  `HasPlaceholders`, `Unspecified`}; tools auto-apply only `MachineApplicable` (that is what
  `cargo fix` does). Parsers must tolerate new enum values
  ([rustc JSON](https://doc.rust-lang.org/rustc/json.html),
  [rustfix types](https://doc.rust-lang.org/nightly/nightly-rustc/src/rustfix/diagnostics.rs.html)).
- **Elm** shows the user's own code, points at the exact spot, gives an example of the right form
  and links a doc page; it also has `--report=json`
  ([Compiler Errors for Humans](https://elm-lang.org/news/compiler-errors-for-humans),
  [Compilers as Assistants](https://elm-lang.org/blog/compilers-as-assistants)). Front-end lesson
  from the same discussion: suppress cascades (poison the failed node's type) and point at the
  real offending token.
- **LSP** code actions carry a `WorkspaceEdit` and `isPreferred` ("used by the auto fix command";
  set it when the quick fix properly addresses the error)
  ([LLVM LSP CodeAction](https://llvm.org/docs/doxygen/structllvm_1_1lsp_1_1CodeAction.html)).
- **SARIF 2.1.0** (OASIS, errata 01, 2023) models fixes as
  `fixes[].artifactChanges[].replacements[]{deletedRegion, insertedContent}` — good for CI and
  GitHub code scanning, too verbose for an agent's context
  ([SARIF 2.1.0](https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/sarif-v2.1.0-errata01.html)).
- **Tool output design (Anthropic).** Offer `concise`/`detailed` response formats (concise ≈ ⅓ of
  the tokens in their example); paginate/truncate with sensible defaults and *say how to narrow*;
  errors must give "specific and actionable improvements, rather than opaque error codes or
  tracebacks"; return meaningful names, not opaque IDs; namespace tool names
  ([Writing effective tools for agents](https://www.anthropic.com/engineering/writing-tools-for-agents)).

### 1.3 Edit formats and edit safety

- **Search/replace vs unified diff.** Aider's 2023 laziness benchmark: unified diffs took GPT-4
  Turbo from 20% to 61% vs SEARCH/REPLACE
  ([aider](https://aider.chat/docs/unified-diffs.html)). Newer evidence (Diff-XYZ, NeurIPS 2025):
  search-replace is the most effective representation for larger models; hunk headers are a
  global constraint models get wrong ([Diff-XYZ](https://neurips.cc/virtual/2025/131707)).
- **Uniqueness guardrail.** Claude-style `str_replace` rejects an `old_str` that matches 0 or >1
  times and tells the agent to add context (see the reference memory tool in the Anthropic SDK and
  ports such as [ExAthena](https://hexdocs.pm/ex_athena/ExAthena.Tools.Edit.html)).
- **Context-anchored patches.** Codex's `apply_patch` (V4A) avoids line numbers: `*** Begin Patch`,
  per-file `Add/Update/Delete`, `@@` scope lines, ±context
  ([V4A write-up](https://codex.danielvaughan.com/2026/03/31/codex-cli-apply-patch-v4a-diff-format/)).
- **Hash anchors.** "Hashline" tags each line with a short content hash; edits name the hash, and
  a stale hash aborts the edit instead of guessing
  ([hashline](https://github.com/kebbbnnn/hashline),
  [overview](https://inventivehq.com/blog/oh-my-pi-hash-anchored-editing)). Reported gains are
  unverified here.
- **AST/symbol edits.** CODESTRUCT gives agents `readCode`/`editCode` over named AST entities with
  syntax-validated transforms: +1.2–5.0% pass@1 on SWE-bench Verified across six models, 12–38%
  fewer tokens, and empty-patch failures for GPT-5-nano down from 46.6% to 7.2%
  ([CODESTRUCT](https://arxiv.org/abs/2604.05407)). Serena exposes symbol-level tools
  (`find_symbol`, `insert_after_symbol`, …) over LSP via MCP
  ([Serena](https://www.greptile.com/grepository/serena)). Unison identifies definitions by AST hash
  ([Unison big idea](https://unison-lang.org/docs/the-big-idea)).
- **How a language makes edits safe** (synthesis): (1) one canonical formatting, so search text is
  predictable; (2) explicit block closers (`end`), so a dropped indent cannot silently move code
  into another block — current Yukon already chose `end`; (3) every top-level item has a unique,
  stable name (`fn area`, `test "area works"`), so edits can target symbols; (4) the toolchain
  rejects any edit that does not parse and reports what it would break, before writing.

### 1.4 Tests, REPL, profiling

- **Tests as the loop signal.** Claude Code's guidance: give the agent a pass/fail check it can
  run, and show evidence (command + result) instead of claiming success
  ([best practices](https://code.claude.com/docs/en/best-practices)). Agentless uses reproduction
  tests to choose among candidate patches
  ([Agentless](https://arxiv.org/html/2407.01489v2)); writing a fail-to-pass test before the fix is
  hard (GPT-4o 23.6% on TDD-Bench Verified) ([TDD-Bench](https://arxiv.org/html/2412.02883v1)), so
  the toolchain must make "run just this test, see exactly why it failed" cheap.
- **Machine test streams.** `go test -json` emits newline-delimited events
  `{Time, Action: start|run|pause|cont|pass|fail|skip|output|bench, Package, Test, Elapsed, Output}`
  ([test2json](https://pkg.go.dev/cmd/test2json)) — a proven, streamable design.
- **REPL state.** CodeAct/OpenHands keep a live IPython kernel so agents iterate without
  re-running setup ([CodeAct](https://arxiv.org/html/2402.01030v4)). Risk: hidden state diverges from
  the file. Mitigation: the REPL can list its bindings and export them as a script.
- **Profilers for agents.** SWE-Perf shows a large gap between models and experts on real
  performance PRs ([SWE-Perf](https://arxiv.org/abs/2507.12415v1)); no study found yet on
  profiler output formats for agents. Inference from §1.2: a short ranked table of hot functions
  with source spans and self/total %, not a flame graph.

### 1.5 MCP and docs

- **MCP tools** may declare `outputSchema` and return `structuredContent` (plus the same JSON as a
  text block for older clients); annotations `readOnlyHint`, `destructiveHint`, `idempotentHint`
  are hints only ([MCP 2025-06-18 tools](https://modelcontextprotocol.io/specification/2025-06-18/server/tools)).
- **Language MCP servers.** gopls ships `gopls mcp` (experimental) with tools such as
  `go_diagnostics`, `go_file_context`, `go_package_api`, `go_search`, `go_rename_symbol`, and
  `gopls mcp -instructions` that prints a usage workflow for models
  ([comparison](https://mcpservers.org/servers/hloiseaufcms/mcp-gopls)).
  [mcp-language-server](https://dev.co/ai/mcp/mcp-language-server) bridges any LSP but edits by line
  numbers — the weak spot Serena avoids.
- **llms.txt** ([llmstxt.org](https://llmstxt.org/)): Markdown; H1 name (only required part);
  blockquote summary; optional prose; H2 sections of `[name](url): note` links; an `## Optional`
  section that can be dropped for short contexts; every page also as `page.md`. `llms-full.txt`
  is a de facto convention, not part of the proposal. No major provider has confirmed it reads
  these files, so treat it as cheap and optional, not as the main channel.

---

## 2. Design rules for ptl2 (derived)

1. **One call, all problems.** `check` returns every independent diagnostic, cascades suppressed.
2. **Every diagnostic is actionable**: stable code, exact span, a snippet of the user's own code
   with the enclosing `fn`/`test` named, a hint, and — when known — a fix with an applicability.
3. **Never make the agent count lines.** Spans have lines/cols for tools, but every message also
   names the symbol and shows the line text. Edits target symbols or unique text, never bare
   line numbers.
4. **Guard every write.** Any edit/fix that does not parse is rejected; nothing is half-written.
   Stale anchors are rejected, never relocated.
5. **Bounded, explicit output.** Defaults keep each response < ~2k tokens; overflow says what was
   cut and the flag to see more. Empty success is said out loud.
6. **One schema everywhere.** CLI `--json`, MCP `structuredContent`, and REPL replies use the same
   objects; each top-level object has `"schema": "ptl.<kind>/1"`.
7. **Deterministic.** Same input → byte-identical JSON (sorted diagnostics, seeded RNG by default
   under `--json`, no timestamps unless asked).

---

## 3. Spec

### 3.1 CLI conventions

| Rule | Value |
|---|---|
| Machine mode | `--json` on every command. One JSON document on stdout; streams (`test`, `run --stream`) are NDJSON, one object per line, last line `{"type":"summary",…}`. |
| Human mode | Default. Same content, Elm-style text with carets and the friendly voice. |
| stderr | Never carries JSON. Only crashes of the tool itself. |
| Verbosity | `--format concise` (default under `--json`) or `--format detailed` (adds `related`, `notes`, `docs`, full snippets). |
| Limits | `--max-diagnostics N` (default 50), `--max-output-bytes N` (program stdout in `run --json`, default 16 KiB). Overflow → `"truncated": {"omitted": n, "hint": "use --max-diagnostics 200 or check one file"}`. |
| Paths | Relative to the project root, `/` separators. |
| Columns | 1-based, counted in Unicode scalar values (same as today's `error.rs`). |
| Version | `potato version --json` → `{"schema":"ptl.version/1","version":"2.0.0","codename":"Yukon","schemas":["ptl.check/1",…]}`. |

**Exit codes** (all commands):

| Code | Meaning |
|---|---|
| 0 | success (no errors; warnings allowed) |
| 1 | the program/check/test failed (diagnostics, failed tests, runtime error) |
| 2 | usage error (bad flags, missing file) — JSON `{"schema":"ptl.usage/1","message","hint"}` |
| 3 | edit rejected (does not apply, ambiguous, stale, or would not parse) |
| 4 | timeout or resource limit hit |
| 70 | internal tool bug (please report) |

### 3.2 Commands

| Command | Purpose |
|---|---|
| `potato spec [--json] [--section NAME]` | The whole language, one page (< 2,500 tokens). `--json` → `{schema:"ptl.spec/1", version, markdown, sections:[{id,title,tokens}]}`. |
| `potato check [paths…] [--json]` | Parse + resolve + type check. Returns all diagnostics. |
| `potato fmt [paths…] [--check] [--json]` | Canonical form. `--json --check` lists files that differ with a fix that reformats them. |
| `potato fix [paths…] [--only CODE…] [--level machine\|maybe] [--dry-run] [--json]` | Apply fixes. Default level `machine`. Re-checks after applying; loops until stable (max 5 passes). Returns applied fixes and remaining diagnostics. |
| `potato explain CODE [--json]` | Long explanation of a code: what, why, wrong example, right example, related codes. |
| `potato outline [file] [--json]` | The file's symbols: `fn`, `test`, `type`, top-level `let`/`var`, each with span, signature, a 1-line doc, and a content hash. |
| `potato show SYMBOL [--json]` | Source of one symbol (e.g. `area`, `test:"area works"`, `main.ptl::area`), with hash. |
| `potato edit --json < request` | Apply a guarded edit request (§3.6). |
| `potato run FILE [--json] [--stream] [--timeout S] [--seed N] [--input TEXT]` | Run. `--json` → `ptl.run/1`. |
| `potato test [paths…] [--filter TEXT] [--json] [--fail-fast]` | Run `test` blocks. NDJSON events `ptl.test/1`. |
| `potato repl [--keep] [--json]` | REPL. `--json` = JSON-lines protocol on stdin/stdout (§3.8). |
| `potato profile FILE [--json] [--top N]` | Run under the sampling/instrumenting profiler; ranked hot spots (§3.9). |
| `potato mcp` | MCP server on stdio (§3.10). |
| `potato docs [--llms\|--llms-full\|--md PAGE]` | Print `llms.txt`, `llms-full.txt`, or one doc page in Markdown (§3.11). |

### 3.3 Core JSON objects

**Span** (backward compatible: `line`, `col`, `len` exist today):

```json
{"line": 12, "col": 9, "len": 5, "end_line": 12, "end_col": 14}
```

`len` counts characters on the start line; `end_line`/`end_col` (exclusive) are added for
multi-line spans. A zero-length span is an insertion point.

**Diagnostic** (`ptl.diagnostic/1`):

```json
{
  "code": "E107",
  "severity": "error",
  "file": "src/main.ptl",
  "span": {"line": 12, "col": 5, "len": 5, "end_line": 12, "end_col": 10},
  "symbol": "fn tally",
  "message": "`total` was made with `let`, so it can't change.",
  "hint": "Make it with `var` if it needs to change.",
  "snippet": "  11 |     let total = 0\n  12 |     total += x\n     |     ^^^^^ changed here",
  "fixes": [
    {
      "id": "E107.use-var",
      "title": "Change `let total` to `var total` (line 11)",
      "applicability": "machine",
      "edits": [{"file": "src/main.ptl", "span": {"line": 11, "col": 5, "len": 3}, "replacement": "var"}]
    }
  ],
  "fix": {"span": {"line": 11, "col": 5, "len": 3}, "replacement": "var"},
  "related": [{"file": "src/main.ptl", "span": {"line": 11, "col": 9, "len": 5}, "message": "made here"}],
  "docs": "potato explain E107"
}
```

| Field | Rule |
|---|---|
| `code` | Stable forever (§3.4). Unknown codes must be tolerated by clients. |
| `severity` | `error` \| `warning` \| `info`. Only `error` sets exit 1. |
| `symbol` | Enclosing item (`fn name`, `test "name"`, `type Name`, or `top level`). Lets the agent target an edit without line numbers. |
| `snippet` | The user's own lines (the error line ± 1, plus the enclosing header if it is not adjacent), caret-marked. Omitted in `concise` only when the line is > 200 chars. |
| `fixes[]` | Ordered best first. Each fix is atomic; its `edits` must apply together. |
| `fix` | Kept for 1.x/2.0-alpha clients: copy of the first single-edit, same-file fix, or `null`. |
| `related`, `docs` | `detailed` format only (`docs` is always present in `detailed`). |

**Fix applicability** (rustc semantics, short names):

| Value | Meaning | Who applies |
|---|---|---|
| `machine` | Keeps the author's intent and always parses and checks. | `potato fix` applies automatically. |
| `maybe` | Likely right, always parses; meaning may differ. | `potato fix --level maybe`, or the agent after reading. |
| `placeholder` | Has `⟨…⟩` holes the agent must fill; does not parse as is. | Never automatic. |

A fix is published only if the compiler applied it to an in-memory copy and the result parsed
(and for `machine`, the code disappeared without new errors). This invariant is tested in CI.

**Check result** (`ptl.check/1`):

```json
{
  "schema": "ptl.check/1",
  "ok": false,
  "files": 3,
  "counts": {"error": 2, "warning": 1},
  "diagnostics": [ … ],
  "truncated": null
}
```

Diagnostics are sorted by file, line, col, code. Empty success is
`{"schema":"ptl.check/1","ok":true,"files":3,"counts":{"error":0,"warning":0},"diagnostics":[]}`
and human mode prints `All good: 3 files, no problems.`

**Run result** (`ptl.run/1`):

```json
{
  "schema": "ptl.run/1",
  "ok": false,
  "exit_code": 1,
  "stdout": "loading...\n",
  "stdout_truncated": false,
  "duration_ms": 41,
  "error": { …diagnostic with code R201…,
             "stack": [{"symbol": "fn mean", "file": "main.ptl", "span": {…}},
                       {"symbol": "top level", "file": "main.ptl", "span": {…}}],
             "locals": {"total": "0", "n": "0"} }
}
```

`locals` (detailed format only) shows the innermost frame's values, each rendered ≤ 80 chars.
With `--stream`, output arrives as `{"type":"stdout","text":…}` events and the result is the
last line.

### 3.4 Error codes

Keep today's ranges and add new ones. Codes never change meaning; retired codes stay reserved.

| Range | Area | Status |
|---|---|---|
| `E100–E199` | syntax and name resolution (`check`) | exists (E100–E121) |
| `R200–R299` | runtime (`run`, `test`, baked runtimes, same codes everywhere) | exists (R200–R213) |
| `T300–T399` | types: mismatch, unknown type, missing annotation on param, inconsistent returns, `any` reaching a typed op | new (phase 3) |
| `X400–X499` | tensors: shape mismatch (with both shapes), dtype mismatch, bad axis, broadcast failure, grad of non-scalar | new (phase 4) |
| `W500–W599` | warnings/lints: unused name, unreachable code, shadowing, test with no assert, non-canonical format | new |
| `A600–A699` | agent-interface errors (tool use, not the program): see below | new |
| `I700–I799` | internal/tool limits: timeout, output cap, recursion cap of the checker | new |

Agent-interface codes (returned by `edit`, `fix`, `mcp`; exit 3):

| Code | Meaning | Message must say |
|---|---|---|
| `A600` | edit target not found | closest symbol names / closest text match with its line |
| `A601` | `old_text` matches more than once | the count and each match's symbol, "add surrounding lines or target a symbol" |
| `A602` | stale anchor: symbol hash differs | current hash and a fresh `potato show` hint |
| `A603` | edit result does not parse | the diagnostics of the would-be file; file left unchanged |
| `A604` | edit result breaks the check (only with `"require":"check"`) | the new diagnostics |
| `A605` | overlapping edits in one request | the two edit indexes |
| `A606` | unknown symbol kind/selector syntax | the selector grammar |

`potato explain CODE --json` → `{schema:"ptl.explain/1", code, title, summary, why, wrong, right, fix_kinds, related}`; `wrong`/`right` are ≤ 6-line ptl examples that are checked in CI (the `wrong` example must produce exactly that code; the `right` one must pass).

### 3.5 Fix format

- **Inside diagnostics**: `fixes[].edits[]` with `{file, span, replacement}` (above). Multi-edit,
  multi-file fixes are allowed (e.g. a rename).
- **Applying**: `potato fix` applies edits bottom-up per file, refuses overlapping edits (`A605`),
  re-parses, runs `fmt` on touched symbols only, then re-checks. Output:

```json
{"schema":"ptl.fix/1","applied":[{"id":"E107.use-var","file":"src/main.ptl","symbol":"fn tally"}],
 "skipped":[{"id":"E105.did-you-mean","reason":"applicability maybe"}],
 "remaining":[ …diagnostics… ], "diff": "--- a/src/main.ptl\n+++ b/src/main.ptl\n@@ …"}
```

  `diff` is a unified diff of the result for the agent to review (not to apply).
- **SARIF export**: `potato check --sarif` writes SARIF 2.1.0 for CI/code scanning; fixes map to
  `fixes[].artifactChanges[].replacements[]`. Not the agent path.
- **LSP**: the same fixes become `CodeAction`s with `isPreferred = (applicability == "machine")`.

### 3.6 Guarded edits (`potato edit`, MCP `ptl_edit`)

Three addressing modes, safest first. All modes: whole request is atomic; result must parse
(`A603`) and is formatted; `"require": "check"` also demands no new errors (`A604`).

```json
{
  "schema": "ptl.edit/1",
  "file": "src/main.ptl",
  "require": "parse",
  "edits": [
    {"replace_symbol": "fn area", "if_hash": "b3f1c2", "with": "fn area(w: float, h: float) -> float\n    return w * h\nend"},
    {"insert_after": "fn area", "text": "\nfn perimeter(w: float, h: float) -> float\n    return 2.0 * (w + h)\nend"},
    {"old_text": "say \"big\"", "new_text": "say \"large\"", "in": "fn report"},
    {"delete_symbol": "test \"old case\""}
  ]
}
```

| Op | Rule |
|---|---|
| `replace_symbol` / `delete_symbol` / `insert_before` / `insert_after` | Target by selector: `fn NAME`, `test "NAME"`, `type NAME`, `let NAME`/`var NAME` (top level), optionally `path::` prefix. Replacement must be exactly one item of the same kind (for `replace_symbol`). |
| `old_text` → `new_text` | Exact match after normalizing trailing spaces; must match exactly once in the scope (`in` symbol, else whole file) — `A600`/`A601` otherwise. `"all": true` replaces every match. |
| `if_hash` | Optional optimistic lock: first 6 hex of a hash of the symbol's canonical (formatted) text, as given by `outline`/`show`. Mismatch → `A602`, nothing written. |

Result: `{"schema":"ptl.edit/1-result","ok":true,"changed":["fn area","fn perimeter"],"hashes":{"fn area":"9ac0e4",…},"diagnostics":[…]}` — returns the post-edit check diagnostics so the
agent does not need a second call. Plain text-editor tools (Claude `str_replace`, Codex
`apply_patch`) keep working; `potato check` after them gives the same guardrail, and
`potato mcp` documents the symbol tools as preferred.

**Language rules that support this** (most already true in Yukon): one canonical form; blocks
close with `end`; top-level `fn`/`test`/`type` names are unique per file (E118/E119); no
overloading; one item per top-level definition.

### 3.7 Tests (`ptl.test/1`, NDJSON)

```json
{"type":"start","files":2,"tests":14}
{"type":"pass","test":"area works","file":"geo.ptl","ms":0.4}
{"type":"fail","test":"mean of empty","file":"stats.ptl","ms":0.2,
 "failure":{"code":"R209","span":{…},"symbol":"test \"mean of empty\"",
            "message":"assert failed: mean([]) == 0.0","left":"nothing","right":"0.0",
            "snippet":"…","output":"…captured say output…"}}
{"type":"summary","ok":false,"passed":13,"failed":1,"skipped":0,"ms":12,
 "rerun":"potato test stats.ptl --filter \"mean of empty\" --json"}
```

`assert a == b` records both sides (`left`/`right`, rendered ≤ 200 chars). Each failure gives
the exact command to rerun only the failing tests. Captured output is per test, capped at 4 KiB.

### 3.8 REPL protocol (`potato repl --keep --json`)

JSON lines in, JSON lines out; one request → one reply.

| Request | Reply |
|---|---|
| `{"id":1,"eval":"let w = randn(3, 3)"}` | `{"id":1,"ok":true,"value":null,"stdout":"","bindings_changed":["w"]}` |
| `{"id":2,"eval":"w.shape"}` | `{"id":2,"ok":true,"value":"(3, 3)","type":"list[int]"}` |
| `{"id":3,"eval":"w @ [1]"}` | `{"id":3,"ok":false,"error":{…diagnostic X401…}}` (state is unchanged on error) |
| `{"id":4,"cmd":"bindings"}` | `{"id":4,"bindings":[{"name":"w","kind":"let","type":"tensor[f32,(3,3)]","preview":"[[0.12, …]]"}]}` |
| `{"id":5,"cmd":"load","file":"model.ptl"}` | loads/reloads the file's top-level items; reports changed symbols |
| `{"id":6,"cmd":"export"}` | `{"id":6,"script":"let w = randn(3, 3)\n…"}` — the successful inputs as a runnable file |
| `{"id":7,"cmd":"reset"}` | clears state |

`--keep` stores the session in `.potato/repl/<name>.ptlsession` (inputs only, replayed on
start). Values in replies are previews ≤ 200 chars; tensors show shape, dtype, and corners.
Each eval has a default 10 s timeout (`"timeout_s"` overrides).

### 3.9 Profiler (`ptl.profile/1`)

```json
{
  "schema": "ptl.profile/1",
  "total_ms": 812, "mode": "native",
  "hot": [
    {"symbol":"fn dist","file":"knn.ptl","span":{"line":4,"col":1,"len":2},"self_pct":61.2,"total_pct":63.0,"calls":1200000},
    {"symbol":"fn knn","file":"knn.ptl","span":{…},"self_pct":20.1,"total_pct":99.0,"calls":1}
  ],
  "hot_lines": [{"file":"knn.ptl","line":6,"text":"total += (a[i] - b[i]) ^ 2","pct":48.0}],
  "alloc": {"bytes": 104857600, "top": [{"symbol":"fn dist","bytes":96000000}]},
  "notes": ["fn dist is untyped: it runs on the dynamic path. Add parameter types to compile it unboxed (see `potato explain W540`)."]
}
```

Default `--top 10`. `notes` are profiler-generated, typed-path hints (untyped hot function,
list growth in a loop, tensor op on scalars, copy in a loop) — the "fix" field of performance.
`--format detailed` adds call-tree edges; `--speedscope out.json` exports for humans.

### 3.10 MCP server (`potato mcp`)

Stdio transport. Every tool declares `inputSchema` and `outputSchema`, returns
`structuredContent` (the CLI's JSON object) plus the same JSON as text. Server `instructions`
(like `gopls mcp -instructions`) give the workflow: *spec once → outline/show → edit → check →
test → profile*.

| Tool | Input | Output schema | Annotations |
|---|---|---|---|
| `ptl_spec` | `{section?}` | `ptl.spec/1` | readOnly |
| `ptl_explain` | `{code}` | `ptl.explain/1` | readOnly |
| `ptl_check` | `{paths?, format?, max_diagnostics?}` | `ptl.check/1` | readOnly, idempotent |
| `ptl_outline` | `{file}` | `ptl.outline/1` | readOnly |
| `ptl_show` | `{symbol, file?}` | `{symbol, file, span, hash, source}` | readOnly |
| `ptl_edit` | `ptl.edit/1` | `ptl.edit/1-result` | destructive=false (atomic, guarded) |
| `ptl_fix` | `{paths?, only?, level?, dry_run?}` | `ptl.fix/1` | destructive=false |
| `ptl_fmt` | `{paths?, check?}` | `{changed:[file]}` | idempotent |
| `ptl_run` | `{file? \| code?, input?, seed?, timeout_s?}` | `ptl.run/1` | readOnly=false (program may write files) |
| `ptl_test` | `{paths?, filter?, fail_fast?}` | `{summary, failures:[…]}` (only failures listed; passes counted) | — |
| `ptl_repl` | `{session, eval? \| cmd?}` | REPL reply (§3.8) | — |
| `ptl_profile` | `{file, top?}` | `ptl.profile/1` | — |

Resources: `ptl://spec` (SPEC.md), `ptl://codes` (all codes, one line each),
`ptl://explain/{code}`, `ptl://examples/{name}`. No `migrate` tool: migration is a one-time human
step. Tool errors use `isError: true` with an `A6xx` diagnostic in `structuredContent`.

### 3.11 Docs format

| Artifact | Content | Size target |
|---|---|---|
| `SPEC.md` (= `potato spec`) | The normative language page. Already exists. | < 2,500 tokens |
| `llms.txt` (site root, and `potato docs --llms`) | H1 `PotatoLang`; blockquote: "A small language for AI agents: one canonical form, JSON diagnostics with fixes, built-in tensors."; H2 `Docs` (spec.md, agent-interface.md, codes.md), H2 `Examples`, H2 `Optional` (tutorial, history, potato facts). | < 500 tokens |
| `llms-full.txt` | spec + codes table + agent interface + 10 examples, concatenated. | < 12k tokens |
| `*.md` twins | Every HTML page in `docs/` also as `page.md`. | — |
| `codes.md` | One section per code: title, wrong/right example, fix kinds (generated from `explain`). | — |
| `AGENTS.md` snippet (`potato new` writes it) | 10 lines: run `potato check --json` after each edit, `potato test --json`, prefer `ptl_edit` symbol edits, read `potato spec` first. | < 200 tokens |

All examples in docs are extracted and run in CI, so docs cannot drift from the compiler.

---

## 4. Concrete implementation order

1. Extend `PotatoError::to_json`: `end_line/end_col`, `symbol`, `snippet`, `fixes[]` with
   `applicability` (keep `fix`), `ok`/`counts` envelope, sorting, `--max-diagnostics`.
2. Fix invariant test: every published fix applies, parses, and (for `machine`) clears its code.
3. `explain` + `codes.md` + checked wrong/right examples for E100–E121, R200–R213.
4. `outline`, `show`, `edit` with selectors, hashes and `A6xx`.
5. `test --json` NDJSON with `left`/`right` and `rerun`; `run --json` with `stack`.
6. `potato mcp` wrapping 1–5; then REPL protocol; then profiler (with tensors/typed path).
7. `llms.txt`, `llms-full.txt`, `.md` twins, `AGENTS.md` template.

## 5. Risks

- **Too much output.** Snippets and fixes cost tokens; `concise` must stay the default and the
  §6 benchmark must count tokens per resolved task.
- **Wrong `machine` fixes** are worse than none (agents and `fix` apply them blindly). Gate with
  the invariant test; demote to `maybe` when unsure.
- **Symbol edits need unique names.** Nested helpers and anonymous items cannot be targeted;
  `old_text` with `in` scope covers them.
- **REPL drift** from the source file; `export` and `load` limit it, but agents may still rely on
  hidden state. Measure.
- **MCP churn.** Pin the protocol version; keep the CLI as the stable base the MCP server wraps.

## 6. Ablations to run (feeds DESIGN-2.0 §6)

Same tasks and models, toggle one thing at a time; measure first-try pass, attempts, tokens, and
wall time:

1. `fix` field on vs off; `snippet`+`symbol` on vs off.
2. `concise` vs `detailed` diagnostics.
3. Text editing only (`str_replace`/`apply_patch` + `check`) vs `ptl_edit` symbol tools.
4. Edit guardrail (reject unparsable edit) on vs off — expect a cascade reduction like SWE-agent's
   23.4% cascading-edit failures.
5. `potato spec` only vs spec + `llms-full.txt`.
6. Test output with `left`/`right` + `rerun` vs bare pass/fail.

---

## Sources

- SWE-agent: Yang et al., "SWE-agent: Agent-Computer Interfaces Enable Automated Software Engineering", NeurIPS 2024 — https://arxiv.org/abs/2405.15793 , https://arxiv.org/html/2405.15793v3
- Majgaonkar et al., "Understanding Code Agent Behaviour: An Empirical Study of Success and Failure Trajectories", 2025 — https://arxiv.org/abs/2511.00197v1
- "Beyond Resolution Rates: Behavioral Drivers of Coding Agent Success and Failure", 2026 — https://arxiv.org/html/2604.02547v1
- Agentless — https://arxiv.org/html/2407.01489v2
- TDD-Bench Verified — https://arxiv.org/html/2412.02883v1
- SWE-Perf — https://arxiv.org/abs/2507.12415v1
- CodeAct, "Executable Code Actions Elicit Better LLM Agents" — https://arxiv.org/html/2402.01030v4
- OpenHands agents — https://docs.all-hands.dev/usage/agents
- CODESTRUCT: Code Agents over Structured Action Spaces — https://arxiv.org/abs/2604.05407
- Aider: unified diffs — https://aider.chat/docs/unified-diffs.html ; edit formats — https://aider.chat/docs/more/edit-formats.html ; linting — https://aider.chat/2024/05/22/linting.html
- Diff-XYZ benchmark (NeurIPS 2025) — https://neurips.cc/virtual/2025/131707
- Codex apply_patch / V4A (third-party write-up) — https://codex.danielvaughan.com/2026/03/31/codex-cli-apply-patch-v4a-diff-format/
- Hashline — https://github.com/kebbbnnn/hashline ; https://inventivehq.com/blog/oh-my-pi-hash-anchored-editing
- ExAthena Edit tool (mirrors Claude Code's uniqueness rule) — https://hexdocs.pm/ex_athena/ExAthena.Tools.Edit.html
- Serena — https://www.greptile.com/grepository/serena
- mcp-language-server — https://dev.co/ai/mcp/mcp-language-server
- gopls MCP comparison — https://mcpservers.org/servers/hloiseaufcms/mcp-gopls
- Unison — https://unison-lang.org/docs/the-big-idea
- rustc JSON output — https://doc.rust-lang.org/rustc/json.html ; rustfix diagnostics types — https://doc.rust-lang.org/nightly/nightly-rustc/src/rustfix/diagnostics.rs.html
- Elm — https://elm-lang.org/news/compiler-errors-for-humans ; https://elm-lang.org/blog/compilers-as-assistants ; Rust internals discussion — https://internals.rust-lang.org/t/compiler-errors-for-humans/2310
- LSP CodeAction (`isPreferred`) — https://llvm.org/docs/doxygen/structllvm_1_1lsp_1_1CodeAction.html
- SARIF 2.1.0 errata 01 — https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/sarif-v2.1.0-errata01.html
- MCP 2025-06-18 tools spec — https://modelcontextprotocol.io/specification/2025-06-18/server/tools
- Anthropic, "Writing effective tools for agents" — https://www.anthropic.com/engineering/writing-tools-for-agents
- Claude Code best practices — https://code.claude.com/docs/en/best-practices
- go test -json / test2json — https://pkg.go.dev/cmd/test2json
- llms.txt — https://llmstxt.org/
