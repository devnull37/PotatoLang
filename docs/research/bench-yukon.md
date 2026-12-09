# Yukon Phase B and release report (E5)

This is a measured evaluation of a frozen binary, not a release certification. Missing model/arm coverage makes the corresponding release gate FAIL (incomplete evidence). Performance remains TODO until P5/M6 are complete.

Binary SHA-256: `272ae890ed3dd16a10bf836f5b37a9a2142ebfc5b1dec65bf5c626ee2503c37a`. Version: `PotatoLang 2.0.0 "Yukon"`. Core spec: **2371 o200k tokens**. Attempts retain binary/version hashes, Potato spec hashes, source, all diagnostics and hidden-test outcomes.

Evaluation uses the 30 held-out core tasks, three samples per task, two workers and `nice -n 10`. First try is the unassisted draft (one-shot); check loop allows three total evaluations. ED uses the installed native CLIs with an ephemeral MCP tool server that enforces five evaluation runs and confines all edits to the candidate. The native CLI has a 1,800-second response guard; Python P-full has the same budgets. For full-agent arms, “first” means the first task-test evaluation, which can follow static checks/edits; it is not the one-shot pass rate. The original ptl_write draft is also stored. Default CLI temperatures are retained. Native provider interruptions preserve evaluated drafts, the current edited candidate, usage and the remaining run budget; a fresh confined CLI continues from the candidate and last evaluation feedback. A completed successful test is not discarded if the CLI connection fails afterward. GPT-6.1-Sol replaces GPT-6 Luna as requested: high for one-shot/check-loop, xhigh for full-agent runs. No gpt-6-sol is used.

## Key findings

- sonnet-5.5, emitted core: **80.0% first try** versus 100.0% Python; paired gap -20.0 pp [-33.3, -8.9]. Final pass is 96.7% versus 100.0% Python.
- gpt-6.1-sol, emitted core: **70.0% first try** versus 98.9% Python; paired gap -28.9 pp [-44.4, -14.4]. Final pass is 100.0% versus 100.0% Python.
- The leading S1 first-draft failure classes are E108 (36 affected first drafts), timeout (30s per case) (12 affected first drafts). Redeclarations include reused loop names; the frozen core omits an explicit one-declaration-per-scope rule. Timeout failures use this pre-P5 binary.

Partial model/arm results below remain provisional; paired intervals use only matching task/sample pairs. Performance measurements await P5/M6.

## Results

| Model | Arm | First drafts | Closed episodes | First | Within 2 | Final | Mean eval rounds | Rounds to pass | Total tokens/P | First output/P | First gap/P [95% CI] | Final gap/P [95% CI] |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| gpt-6.1-sol | P | 90/90 | 90/90 | 98.9% | 100.0% | 100.0% | 1.01 | 1.01 | 1.00x | 1.00x | unavailable | unavailable |
| gpt-6.1-sol | S1 | 90/90 | 90/90 | 73.3% | 97.8% | 100.0% | 1.29 | 1.29 | 1.43x | 1.37x | -25.6 pp [-41.1, -11.1] | +0.0 pp [+0.0, +0.0] |
| gpt-6.1-sol | S4 | 90/90 | 90/90 | 70.0% | 96.7% | 100.0% | 1.33 | 1.33 | 1.54x | 1.45x | -28.9 pp [-44.4, -14.4] | +0.0 pp [+0.0, +0.0] |
| gpt-6.1-sol | S5-0.8k | 90/90 | 90/90 | 64.4% | 96.7% | 100.0% | 1.39 | 1.39 | 1.47x | 1.28x | -34.4 pp [-51.1, -18.9] | +0.0 pp [+0.0, +0.0] |
| gpt-6.1-sol | S5-1.5k | 20/90 | 20/90 | 75.0% | 100.0% | 100.0% | 1.25 | 1.25 | 1.48x | 1.48x | -25.0 pp [-45.0, -10.0] | +0.0 pp [+0.0, +0.0] |
| mimo-v2.6-flash-free | P | 39/90 | 39/90 | 97.4% | 97.4% | 97.4% | 1.05 | 1.00 | 1.00x | 1.00x | unavailable | unavailable |
| mimo-v2.6-flash-free | S1 | 16/90 | 15/90 | 81.2% | 100.0% | 100.0% | 1.13 | 1.13 | 1.95x | 6.50x | -18.8 pp [-37.5, +0.0] | +0.0 pp [+0.0, +0.0] |
| mimo-v2.6-flash-free | S4 | 1/90 | 0/90 | 0.0% | - | - | - | - | - | 14.77x | unavailable | unavailable |
| nemotron-3.5-lightning-free | P | 38/90 | 38/90 | 76.3% | 76.3% | 76.3% | 1.03 | 1.00 | 1.00x | 1.00x | unavailable | unavailable |
| nemotron-3.5-lightning-free | S1 | 4/90 | 4/90 | 0.0% | 0.0% | 0.0% | 1.25 | - | - | - | -75.0 pp [-100.0, -25.0] | -75.0 pp [-100.0, -25.0] |
| sonnet-5.5 | P | 90/90 | 90/90 | 100.0% | 100.0% | 100.0% | 1.00 | 1.00 | 1.00x | 1.00x | unavailable | unavailable |
| sonnet-5.5 | S1 | 90/90 | 90/90 | 73.3% | 95.6% | 97.8% | 1.31 | 1.27 | 2.49x | 1.82x | -26.7 pp [-40.0, -14.4] | -2.2 pp [-6.7, +0.0] |
| sonnet-5.5 | S4 | 90/90 | 90/90 | 80.0% | 93.3% | 96.7% | 1.27 | 1.21 | 2.70x | 1.96x | -20.0 pp [-33.3, -8.9] | -3.3 pp [-10.0, +0.0] |
| sonnet-5.5 | S5-0.8k | 90/90 | 90/90 | 70.0% | 93.3% | 98.9% | 1.37 | 1.35 | 2.04x | 1.68x | -30.0 pp [-44.4, -16.7] | -1.1 pp [-3.3, +0.0] |
| sonnet-5.5 | S5-1.5k | 20/90 | 20/90 | 75.0% | 95.0% | 95.0% | 1.30 | 1.21 | 2.34x | 2.28x | -25.0 pp [-45.0, -10.0] | -5.0 pp [-15.0, +0.0] |

Planned core coverage (completed episodes; each cell requires 90):

| Model | S1 | P | S4 | S5-0.8k | S5-1.5k | S5-2.5k | F0 | F1 | F2 | DG-concise | DG-detailed | ED-text | ED-ptl | P-full | L-checked |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| gpt-6.1-sol | 90 | 90 | 90 | 90 | 20 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| mimo-v2.6-flash-free | 15 | 39 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| nemotron-3.5-lightning-free | 4 | 38 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| sonnet-5.5 | 90 | 90 | 90 | 90 | 20 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |

Zero means no closed episodes; first-draft counts can still include interrupted repairs. A zero coverage count never means 0% pass.


| CLI model probe | Available | Provider error |
| --- | --- | --- |
| sonnet-5.5 | True | - |
| gpt-6.1-sol | True | - |
| deepseek-v4-pro | False | provider.quota: Go usage limit exceeded (HTTP 429) |
| kimi-k3 | False | provider.quota: Go usage limit exceeded (HTTP 429) |
| glm-5.3 | False | provider.quota: Go usage limit exceeded (HTTP 429) |
| mimo-v2.6-flash-free | True | - |
| nemotron-3.5-lightning-free | True | - |


Paired bootstrap: 10,000 draws, seed 20261009, task clusters; samples are averaged within task before resampling. Intervals are percentile intervals. Differences below 10 points are treated as not significant as pre-registered, even when a percentile interval excludes zero. Intervals do not compensate for an incomplete task/sample matrix. First-try statistics include a valid failed draft even when a later repair times out. Final/round/token statistics require a closed episode; both denominators are shown. Interrupted repairs cannot selectively remove hard first drafts. Token ratios include every failed model call and cached input tokens and use matching task/sample pairs; missing usage makes a token gate unmeasurable. Potato program executions have a 30-second per-case guard. One-shot/check-loop tool requests terminate the episode as protocol failures. Two early Nemotron episodes preceded immediate termination; their observed request costs are retained, so their controlled token ratios (and shared derivatives) are unavailable. An upstream-504 repair following one of those violations is archived as infrastructure evidence. The initial Python baseline used 20 seconds; no Python case reached that guard, so those outcomes are also valid under the common 30-second guard used in subsequent runs.

6 legacy repair calls on 5 episodes received oversized stress-input feedback. They are archived in `legacy-feedback.jsonl` and excluded from the controlled matrix. Only repairs were rerun; their original first drafts and first-try outcomes were preserved. The final repair protocol limits strings to 600 characters, lists to 20 entries, and reports at most two failing task cases. Full hidden evidence remains in each evaluation row.

## Ablations and pre-registered decisions

| Model | Comparison | First [95% CI] | Within 3 [95% CI] | Coverage |
| --- | --- | --- | --- | --- |
| gpt-6.1-sol | S4 − S1 | -3.3 pp [-8.9, +0.0] | +0.0 pp [+0.0, +0.0] | complete |
| mimo-v2.6-flash-free | S4 − S1 | unavailable | unavailable | incomplete |
| sonnet-5.5 | S4 − S1 | +6.7 pp [+1.1, +12.2] | -1.1 pp [-3.3, +0.0] | complete |

S1 is the core spec with the explicit “Not Python” table removed; S4 adds that exact table. The repeated reminders remain in both. S5 pages select whole Markdown/code units under 800/1,500/2,500 o200k-token budgets; frozen texts and counts are published under `specs/`. F0 removes hints and fixes, F1 exposes hints without fixes, F2 exposes both and actually runs `potato fix`; checking a changed fixed program consumes one of the same three evaluation rounds, without billing a model call. DG calls the compiler’s real concise/detailed renderer. ED-text performs exact unique replacements; ED-ptl calls the real guarded edit endpoint and records rejections. L-checked is the real checked-indent compiler; L-indent is unavailable because no front-end flag exists. No results are invented for that arm. F/DG/L conditions share each original S1 first draft, holding the draft fixed to isolate repair feedback; shared rows name their source episode. A shared first generation is counted in each arm’s hypothetical tokens-to-solve, but is not billed again. S4 and S5-2.5k have identical full-spec text at 2,371 tokens.

DG-concise and L-checked are identical to the baseline S1 condition; S5-2.5k is identical to S4. These identical conditions reuse their three original samples and name `shared_episode` in the logs. They are not additional independent measurements.

gpt-6.1-sol: spec-length decision **withheld**, missing complete arms.
gpt-6.1-sol: S4 ≥ S1: **False**.
mimo-v2.6-flash-free: spec-length decision **withheld**, missing complete arms.
nemotron-3.5-lightning-free: spec-length decision **withheld**, missing complete arms.
sonnet-5.5: spec-length decision **withheld**, missing complete arms.
sonnet-5.5: S4 ≥ S1: **True**.

No default is changed from incomplete or inconclusive comparisons. The Phase A ≥3%/one-meaning foreign-form rule remains owned by E4/F5.

The existing Phase A dev-task lexical audit has 231 usable drafts of 300 requested. Forms meeting its ≥3% threshold are below. These are prior elicitation evidence, not new held-out measurements; a frequent form with conflicting semantics does not receive automatic acceptance. The exact source hash and classifications are frozen in `phase-a-decision-evidence.json`.

| Phase A form | Drafts | Share | Meaning classification | E4 decision |
| --- | --- | --- | --- | --- |
| trailing `:` on block header | 101 | 43.7% | one | ACCEPT (W + machine fix) |
| `let` name later changed (reassign, `+=`, `xs.append`, `xs[i] =`) | 62 | 26.8% | one (conflict) | CONFLICT: rule 1 says accept, §2.2 says E107 |
| parameter changed inside its function | 18 | 7.8% | differs | REJECT (error + fix) |
| `'text'` single-quoted string | 11 | 4.8% | one | ACCEPT (W + machine fix) |
| `true/false/none/null/nil` lowercase literals | 10 | 4.3% | one | ACCEPT (W + machine fix) |
| method Yukon does not list (`.isnumeric()`, `.rsplit()`, ...) | 9 | 3.9% | differs | REJECT (error + fix) |

## First-try failures and fix/edit metrics

| Cause | First attempts affected (S1) |
| --- | --- |
| E108: `word` is already declared in this scope; names are made once per scope | 36 |
| timeout (30s per case): Frozen program exceeded the per-case guard | 12 |
| tool_protocol: Tool request in an unassisted condition | 3 |
| E107: `ids` is immutable, it cannot change | 2 |
| R201: /: division by zero | 1 |
| E120: loop variable `i` cannot change | 1 |
| T307: cannot infer the element type of this empty literal | 1 |

| Model | Arm | First-failure stage mix | Fix opportunities | Auto fix actions | Exact model fix acceptance | Exact acceptance rate | Fix-to-pass | Fix-to-pass rate | Rejected edits |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| gpt-6.1-sol | P | {'wrong': 1} | 0 | 0 | 0 | - | 0 | - | 0 |
| gpt-6.1-sol | S1 | {'name/binding': 18, 'timeout (30s per case)': 6} | 0 | 0 | 0 | - | 0 | - | 0 |
| gpt-6.1-sol | S4 | {'name/binding': 22, 'timeout (30s per case)': 5} | 1 | 0 | 0 | 0.0% | 0 | - | 0 |
| gpt-6.1-sol | S5-0.8k | {'name/binding': 17, 'type/shape': 7, 'timeout (30s per case)': 5, 'runtime': 3} | 4 | 0 | 0 | 0.0% | 0 | - | 0 |
| gpt-6.1-sol | S5-1.5k | {'name/binding': 4, 'timeout (30s per case)': 1} | 0 | 0 | 0 | - | 0 | - | 0 |
| mimo-v2.6-flash-free | P | {'wrong': 1} | 0 | 0 | 0 | - | 0 | - | 0 |
| mimo-v2.6-flash-free | S1 | {'name/binding': 2} | 0 | 0 | 0 | - | 0 | - | 0 |
| nemotron-3.5-lightning-free | P | {'tool_protocol': 8, 'runtime': 1} | 0 | 0 | 0 | - | 0 | - | 0 |
| nemotron-3.5-lightning-free | S1 | {'tool_protocol': 3, 'name/binding': 1} | 1 | 0 | 0 | 0.0% | 0 | - | 0 |
| sonnet-5.5 | P | {} | 0 | 0 | 0 | - | 0 | - | 0 |
| sonnet-5.5 | S1 | {'name/binding': 17, 'timeout (30s per case)': 5, 'runtime': 1, 'type/shape': 1} | 4 | 0 | 0 | 0.0% | 0 | - | 0 |
| sonnet-5.5 | S4 | {'name/binding': 12, 'timeout (30s per case)': 6} | 0 | 0 | 0 | - | 0 | - | 0 |
| sonnet-5.5 | S5-0.8k | {'name/binding': 17, 'timeout (30s per case)': 6, 'runtime': 3, 'type/shape': 1} | 3 | 0 | 0 | 0.0% | 0 | - | 0 |
| sonnet-5.5 | S5-1.5k | {'name/binding': 4, 'timeout (30s per case)': 1} | 1 | 0 | 0 | 0.0% | 0 | - | 0 |

Loop fix opportunities are failed evaluations with an exposed machine fix. Model fix acceptance counts exact source transformations by an offered machine fix; it is a conservative lower bound when the model also changes unrelated code. F0/F1 hide fixes, so they have no exposed-fix acceptance denominator. F2 automatic applications and their subsequent hidden-test success are recorded separately. Native opportunities are unique candidate sources with an offered machine fix; edits count when their before/after sources exactly match that fix. Native automatic fix-to-pass requires a subsequent successful evaluation of that exact fixed source.

## Trap and ML-mutation evidence

Direct semantic probes: 1/15 silent (6.7%); runtime range errors without a pointed fix are not credited.

Direct ML mutants: 7/8 pointed catches; 5/8 repaired fixtures pass.

| Probe | Expected | Observed | Expected code | Fixed passes |
| --- | --- | --- | --- | --- |
| trap01_islands | static | static | W500,E107,W504 | - |
| trap02_group_log | static | silent |  | - |
| trap03_inventory_events | static | static | W504,E120 | - |
| trap04_mean_median | same | same |  | - |
| trap05_clock | same | same |  | - |
| trap06_round_half | same | same |  | - |
| trap07_normalize_names | static | static | W504,E124 | - |
| trap08_outline_sums | same | same |  | - |
| trap09_undo_editor | static | static | T308 | - |
| trap10_index_queries | static | static | E126,E122,E126,E122,E104 | - |
| trap11_string_edits | static | static | T309 | - |
| trap12_mod_product | runtime | runtime-without-fix | R202 | - |
| trap13_manager_chain | static | static | T301 | - |
| trap14_float_print | runtime | runtime-without-fix | R202 | - |
| trap15_gray_bits | same | same |  | - |
| mut01_linear_layout | static | static | X401 | False |
| mut02_regression_loss | static | static | X402 | True |
| mut03_score_offsets | static | static | X402 | True |
| mut04_standardize_axis | static | static | X402 | True |
| mut05_softmax_cross_entropy | static | static | W500,W550,X403 | False |
| mut06_label_log_prob | static | static | W500,W551,X406 | True |
| mut07_softmax_keepdims | static | static | X402 | True |
| mut08_bce_logits | runtime | runtime-without-fix | X406 | False |

| Model | Task set | Arm | First drafts | Closed episodes | First | Final | First wrong programs | First gap/P [95% CI] | Final gap/P [95% CI] |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |

The direct mutation audit checks expected X/W codes, not unrelated syntax/name failures. A warning with a machine fix counts as a static catch (E3 rule). Fixed fixtures must independently check and pass hidden edge tests. Agent-generated silent wrong outputs are reported separately from deterministic semantic probes; an unrelated algorithmic error is not relabeled a semantic trap.

The typed `groups.setdefault("u", empty).append("a")` probe checks without a diagnostic and prints `{'u': []}`; Python reference semantics produce `{'u': ['a']}`. The original untyped probe failed earlier with an unrelated T307; both probes are preserved. Integer/float range errors in traps 12/14 have no machine fix, so they do not satisfy the runtime-with-fix gate.

## Release gates (§7.3)

Agent/token release gates use **S4**, whose text is the frozen binary’s emitted full core spec. S1 removes the table for the ablation; spec-size recommendations are separate.

| Gate | Verdict | Evidence / limitation |
| --- | --- | --- |
| Agent, one-shot | FAIL | Selected-cohort numeric thresholds: False; complete S4/P coverage: False. |
| Agent, check loop | FAIL | Reachable-model numeric thresholds: False; complete cross-model evidence required. |
| Tokens | FAIL | Reachable-model token thresholds: False; see per-model measured ratios. |
| Traps | FAIL | 15 deterministic probes; complete selected-cohort S1/P evidence: False. Wrong/unclassified/missing outcomes fail closed. |
| ML mutations | FAIL | Expected static diagnostics or pointed runtime fix; no silent wrong training. Complete S1/P evidence: False. Repair success is reported separately. |
| Correctness | FAIL | All tiers and 1M fuzz cases await P5; frozen VM/interp and fix results below. |
| Speed | FAIL — pending P5/M6 | Unmeasured; performance TODO and exact commands below. |
| Spec | PASS | 2371 o200k tokens; all embedded blocks pass in verification.json. [CI workflow](../../.github/workflows/yukon-docs.yml) runs the same spec-check command. |

The product tagline “The language your agent gets right the first time, and it runs 20x faster than Python.” is **not established** by this run. Best-of-test agent latency is not a language performance benchmark. The 72% phase-1 Sonnet result is contextual: B1 used 50 tasks/one sample; this run uses the held-out 30/three samples. The stored B1 held-out subset is 22/30 (73.3%) first try, 30/30 final, versus Python 30/30 for both.

## Frozen correctness evidence

| Tier | Passed | Failed | Pending | Skipped | Total | Available |
| --- | --- | --- | --- | --- | --- | --- |
| check | 500 | 17 | 0 | 0 | 517 | True |
| interp | 490 | 19 | 8 | 0 | 517 | True |
| vm | 490 | 19 | 8 | 0 | 517 | True |

Published-fix audit: 909 files, 1083 executable fixes, 9 non-executable templates, 77 invariant audit flags, 16 incomplete checks. Audit checks have a 10-second process guard and a 60-second per-fixture budget; timeouts are incomplete evidence. Flagged fixes and compiler responses are retained in `verification.json`; fixture sources are in `fix-fixtures.tar.gz` with hashes in `fix-fixtures.json`. That source snapshot was captured after the audit.

8/8 sampled flags were independently confirmed with an empty `edit` request and `require=parse`, which rejects the fixed source before canonical printing. See `fix-parse-confirmation.json`.

| Fixture | Diagnostic | Fix | Failure evidence |
| --- | --- | --- | --- |
| tests/yukon/codes/E101_wrong.ptl | E123 | E123.rename | E101: expected an expression, found `)` |
| tests/yukon/codes/E112_plusplus_wrong.ptl | W504 | W504.use-let | E112: foreign form is not supported in Yukon |
| tests/yukon/codes/E126_class_wrong.ptl | E122 | E122.indent | E126: foreign form is not supported in Yukon, E109: `x` has not been declared, W500: `x` is never read |
| tests/yukon/codes/E126_class_wrong.ptl | E109 | E109.declare | E126: foreign form is not supported in Yukon, E122: indentation must be 0 spaces here, W500: `x` is never read |
| tests/yukon/codes/E126_try_wrong.ptl | E122 | E122.indent | E123: unknown name `try`, E126: foreign form is not supported in Yukon, E104: `end` has no matching block |
| tests/yukon/codes/E126_try_wrong.ptl | E104 | E104.remove | E123: unknown name `try`, E126: foreign form is not supported in Yukon, E122: indentation must be 0 spaces here |
| tests/yukon/codes/E126_with_wrong.ptl | E122 | E122.indent | E126: foreign form is not supported in Yukon, E104: `end` has no matching block |
| tests/yukon/codes/E126_with_wrong.ptl | E104 | E104.remove | E126: foreign form is not supported in Yukon, E122: indentation must be 0 spaces here |
| bench/agents/results/phaseA/drafts/haiku-5.5/t34_coin_change_s1.ptl | E122 | E122.indent | E122: indentation must be 4 spaces here, E104: `end` has no matching block, E122: indentation must be 4 spaces here, E122: indentation must be 8 spaces here, E104: `end` has no matching block, E104: `end` has no matching block |
| bench/agents/results/phaseA/drafts/haiku-5.5/t35_lcs_s3.ptl | E122 | E122.indent | E122: indentation must be 4 spaces here, E122: block is missing `end`, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E104: `end` has no matching block, E104: `end` has no matching block, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: block is missing `end`, E122: indentation must be 4 spaces here, W505: copy `pi` is changed but the changed value is never read, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, W505: copy `pj` is changed but the changed value is never read, E122: indentation must be 0 spaces here, E104: `end` has no matching block, E104: `end` has no matching block |
| bench/agents/results/phaseA/drafts/haiku-5.5/t35_lcs_s3.ptl | E122 | E122.indent | E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E122: block is missing `end`, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E104: `end` has no matching block, E104: `end` has no matching block, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: block is missing `end`, E122: indentation must be 4 spaces here, W505: copy `pi` is changed but the changed value is never read, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, W505: copy `pj` is changed but the changed value is never read, E122: indentation must be 0 spaces here, E104: `end` has no matching block, E104: `end` has no matching block |
| bench/agents/results/phaseA/drafts/haiku-5.5/t35_lcs_s3.ptl | E122 | E122.indent | E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E122: block is missing `end`, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, E104: `end` has no matching block, E104: `end` has no matching block, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: block is missing `end`, E122: indentation must be 4 spaces here, W505: copy `pi` is changed but the changed value is never read, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, W505: copy `pj` is changed but the changed value is never read, E122: indentation must be 0 spaces here, E104: `end` has no matching block, E104: `end` has no matching block |
| bench/agents/results/phaseA/drafts/haiku-5.5/t35_lcs_s3.ptl | E122 | E122.indent | E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E122: block is missing `end`, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, E104: `end` has no matching block, E104: `end` has no matching block, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: block is missing `end`, E122: indentation must be 4 spaces here, W505: copy `pi` is changed but the changed value is never read, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, W505: copy `pj` is changed but the changed value is never read, E122: indentation must be 0 spaces here, E104: `end` has no matching block, E104: `end` has no matching block |
| bench/agents/results/phaseA/drafts/haiku-5.5/t35_lcs_s3.ptl | E122 | E122.indent | E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E122: block is missing `end`, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E104: `end` has no matching block, E104: `end` has no matching block, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: block is missing `end`, E122: indentation must be 4 spaces here, W505: copy `pi` is changed but the changed value is never read, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, W505: copy `pj` is changed but the changed value is never read, E122: indentation must be 0 spaces here, E104: `end` has no matching block, E104: `end` has no matching block |
| bench/agents/results/phaseA/drafts/haiku-5.5/t35_lcs_s3.ptl | E122 | E122.indent | E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E122: block is missing `end`, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E104: `end` has no matching block, E104: `end` has no matching block, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: block is missing `end`, W505: copy `pi` is changed but the changed value is never read, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, W505: copy `pj` is changed but the changed value is never read, E122: indentation must be 0 spaces here, E104: `end` has no matching block, E104: `end` has no matching block |
| bench/agents/results/phaseA/drafts/haiku-5.5/t35_lcs_s3.ptl | E122 | E122.indent | E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E122: block is missing `end`, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E104: `end` has no matching block, E104: `end` has no matching block, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: block is missing `end`, E122: indentation must be 4 spaces here, W505: copy `pi` is changed but the changed value is never read, E126: only `if` blocks have `elif` or `else` arms, W505: copy `pj` is changed but the changed value is never read, E122: indentation must be 0 spaces here, E104: `end` has no matching block, E104: `end` has no matching block |
| bench/agents/results/phaseA/drafts/haiku-5.5/t35_lcs_s3.ptl | E122 | E122.indent | E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E122: block is missing `end`, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E104: `end` has no matching block, E104: `end` has no matching block, E122: indentation must be 4 spaces here, E122: indentation must be 4 spaces here, E126: only `if` blocks have `elif` or `else` arms, E122: block is missing `end`, E122: indentation must be 4 spaces here, W505: copy `pi` is changed but the changed value is never read, E126: only `if` blocks have `elif` or `else` arms, E122: indentation must be 4 spaces here, W505: copy `pj` is changed but the changed value is never read, E104: `end` has no matching block, E104: `end` has no matching block |
| bench/agents/results/phaseA/drafts/kimi-k3/t11_eval_expr_s1.ptl | T301 | T301.guard | W504: `p` is a var but is never assigned, W504: `r` is a var but is never assigned, W504: `r2` is a var but is never assigned, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T300: expected tuple[int, int, bool], found tuple[int, int \| None, bool] |
| bench/agents/results/phaseA/drafts/kimi-k3/t11_eval_expr_s1.ptl | T301 | T301.guard | W504: `p` is a var but is never assigned, W504: `r` is a var but is never assigned, W504: `r2` is a var but is never assigned, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T300: expected tuple[int, int, bool], found tuple[int, int \| None, bool] |
| bench/agents/results/phaseA/drafts/kimi-k3/t11_eval_expr_s1.ptl | T301 | T301.guard | W504: `p` is a var but is never assigned, W504: `r` is a var but is never assigned, W504: `r2` is a var but is never assigned, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T301: this value may be None; narrow it before use, T300: expected tuple[int, int, bool], found tuple[int, int \| None, bool] |

## Open issues

- DeepSeek V4 Pro, Kimi K3 and GLM 5.3 return `Go usage limit exceeded` (HTTP 429, weekly quota). Connectivity evidence is stored in `availability.json`; these are unavailable, not 0%-pass models.
- GPT-6.1-Sol replaces GPT-6 Luna as requested; Opus/Haiku from the original plan are unmeasured. OpenCode fallbacks are MiMo V2.6 Flash and Nemotron 3.5 Lightning. The latter is [30B total / 3B active](https://build.nvidia.com/nvidia/nemotron-3.5-lightning-30b-a3b/modelcard), the smaller-model cohort; its hosted revision and serving quantization are undisclosed.
- L-indent has no supported front-end flag. Full-agent first-completion token counts cannot be attributed per evaluation run; total episode usage is reported instead.
- Missing arms/samples are visible in coverage counts. All release claims require a complete matrix.
- The fix audit flags 76 machine fixes and one maybe fix; 16 checks are incomplete. The public outline endpoint serves as the parse oracle and also checks canonical symbol output. The flags include definite remaining parse errors; inspect raw evidence before assigning every flag to the compiler’s parse-only invariant.
- Repaired ML fixtures mut01, mut05 and mut08 fail independently: singleton-batch bias broadcast (X402), integer-label cross-entropy (X403), and scalar maximum (T303), respectively. Fixture/API agreement needs review; these repairs cannot be credited as working.
- E108 redeclarations (including reuse after a loop) are a major first-try failure class; the core spec does not state the no-shadowing/one-declaration-per-scope rule explicitly. Some otherwise valid VM programs time out at the 30-second hidden-test limit. These are agent-eval failures on this frozen pre-P5 binary, not performance release measurements.
- P5/M6 performance, JIT/asm corpus parity and the million-program differential fuzz gate remain open.

## Performance: TODO after P5/M6

Run these commands after the P5 owner finishes. Build in E5 scratch with two cargo workers, freeze the result again, pin an allowed CPU, publish raw best-of-seven/median measurements, and list every unimplemented §4.7 row. The existing runnable perf subset does not certify the complete 20-benchmark release suite.

```sh
cd /root/PotatoLang
E5_SCRATCH=/root/.cache/ptl-targets/e5
mkdir -p "$E5_SCRATCH"
mkdir -p bench/perf/results bench/agents/results/phaseB
export TMPDIR="$E5_SCRATCH" CARGO_TARGET_DIR="$E5_SCRATCH/build" PYTHONPYCACHEPREFIX="$E5_SCRATCH/pycache"
export PTL_THREADS=1 OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 MKL_NUM_THREADS=1 NUMEXPR_NUM_THREADS=1 RAYON_NUM_THREADS=1
cp /proc/cpuinfo bench/perf/results/e5-cpuinfo.txt
export PTL_SIMD=$(python3 -c 'from pathlib import Path; s=Path("/proc/cpuinfo").read_text(); print("avx2" if "avx2" in s and "fma" in s else "baseline")')
nice -n 10 cargo build --manifest-path potato_lang/Cargo.toml --release -j 2
cp "$CARGO_TARGET_DIR/release/potato" "$E5_SCRATCH/potato-after-p5"
export POTATO_BIN="$E5_SCRATCH/potato-after-p5"
sha256sum "$POTATO_BIN" > bench/agents/results/phaseB/perf-potato.sha256
gzip -c "$POTATO_BIN" > bench/agents/results/phaseB/perf-potato.gz
E5_CPU=$(python3 -c 'import os; print(min(os.sched_getaffinity(0)))')
nice -n 10 python3 bench/perf/p5.py --binary "$POTATO_BIN" --suite perf --runs 7 --cpu "$E5_CPU" --json bench/perf/results/e5-p5-perf.json
nice -n 10 python3 bench/perf/p5.py --binary "$POTATO_BIN" --suite speed --runs 7 --cpu "$E5_CPU" --json bench/perf/results/e5-p5-speed.json
nice -n 10 python3 bench/perf/run.py --potato "$POTATO_BIN" --no-build --runs 7 --cpu "$E5_CPU" --json bench/perf/results/e5-release.json
nice -n 10 python3 tests/yukon/run.py --potato "$POTATO_BIN" --tiers interp,vm,jit,asm --jobs 2 --json > bench/agents/results/phaseB/corpus-after-p5.json
nice -n 10 python3 scripts/p5-parity.py --binary "$POTATO_BIN" --output bench/agents/results/phaseB/parity-after-p5.json
nice -n 10 cargo build --manifest-path potato_lang/Cargo.toml --release --example p5_fuzz -j 2
nice -n 10 python3 scripts/fuzz-yukon-jit.py --binary "$CARGO_TARGET_DIR/release/examples/p5_fuzz" --count 1000000 > bench/agents/results/phaseB/fuzz-after-p5.log
rm -rf -- "$E5_SCRATCH"
```

These commands intentionally leave unavailable measurements unavailable. Peak RSS/instruction counts are retained when supported; allocation counts, separate JIT compile attribution and remaining tensor/PyTorch/OpenBLAS/STREAM rows need their owning WPs’ instrumentation.

## Reproduce agent evaluation

```sh
E5_SCRATCH=/root/.cache/ptl-targets/e5
mkdir -p "$E5_SCRATCH"
export TMPDIR="$E5_SCRATCH" TIKTOKEN_CACHE_DIR="$E5_SCRATCH/tiktoken-cache" UV_CACHE_DIR="$E5_SCRATCH/uv-cache"
export PYTHONPYCACHEPREFIX="$E5_SCRATCH/pycache"
gzip -dc bench/agents/results/phaseB/frozen-potato.gz > "$E5_SCRATCH/potato"
chmod +x "$E5_SCRATCH/potato"
nice -n 10 uv venv --python 3.14.7 "$E5_SCRATCH/venv"
nice -n 10 uv pip install --python "$E5_SCRATCH/venv/bin/python" tiktoken==0.14.0
E5_MODELS="sonnet-5.5 gpt-6.1-sol mimo-v2.6-flash-free nemotron-3.5-lightning-free"
E5_ARMS="P S1 S4 S5-0.8k S5-1.5k S5-2.5k F0 F1 F2 DG-concise DG-detailed P-full ED-text ED-ptl L-checked"
nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b.py --models $E5_MODELS --arms $E5_ARMS
nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b.py --models $E5_MODELS --set trap --arms S1 P
nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b.py --models $E5_MODELS --set ml --arms S1 P
nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b_verify.py
nice -n 10 python3 bench/agents/phase_b_report.py
rm -rf -- "$E5_SCRATCH"
```

When OpenCode quota is available, use the same frozen-binary setup and run `nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b.py --models deepseek-v4-pro kimi-k3 glm-5.3` (then repeat for `--set trap --arms S1 P` and `--set ml --arms S1 P`). Unavailable calls stop the batch and are excluded.

OpenCode v2 isolation follows its official [MCP configuration](https://opencode.ai/v2/docs/mcp-servers), [agent permission rules](https://opencode.ai/v2/docs/agents), and [snapshot setting](https://opencode.ai/v2/docs/snapshots). Per-episode standalone configurations disable snapshots. Paid one-shot profiles deny tools; free endpoints require the native toolkit to remain declared, so these profiles require approval with no approval input. Actual one-shot tool calls fail the episode rather than being rerolled. Full-agent profiles allow the candidate MCP tools; unrelated completed actions fail the episode. OpenCode full-agent profiles use its default Code Mode with the `potato_e5` namespace; the execute/search envelope is allowed only for the confined MCP functions and tool discovery. Rejected full-agent requests and OpenCode’s finish response envelope do not count as external actions. One-shot profiles reject any tool request, including a denied request, except that finish envelope. Python one-shot receives no separate spec document (the empty text is hashed); its full task prompt and language instructions are separately hashed.
