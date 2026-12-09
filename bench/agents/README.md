# Agent benchmark harness v2

`runner.py` writes one JSONL record per model attempt. Attempt numbers and samples are
1-based; `sample` identifies a repeated task/model/arm run. Every row stores the full
attempt code in `code`, the first response in `first_attempt_code`, its SHA-256
`code_hash`, test counts, timing, tokens, diagnostic codes and full diagnostic objects.
`foreign_forms` and `unknown_names` use structured diagnostic tags when present, with
fallback extraction for the current CLI diagnostic format. `fix_offered` records whether
any diagnostic offered a machine fix. `fix_applied` is true when an offered fix exactly
transformed the preceding attempt into this attempt.

Example:

```sh
python3 bench/agents/runner.py --lang python ptl --model cmd \
  --tasks all --repeat 3 --repairs 3 --shuffle 1 --arm S1
python3 bench/agents/report.py bench/agents/results/<run>.jsonl
```

Model command settings still come from `BENCH_CMD` and `BENCH_MODEL_NAME`. The run
metadata sidecar records those settings, task order, runtime/version information, and the
selected arm configuration. `arms.json` contains the named experiment configurations;
`--arms-file` can select another JSON file with the same `arms` mapping. S1 is the default.

`report.py` accepts both v2 attempt rows and the original B1 episode rows. It aggregates
attempts back into episodes and retains the B1 summary and Python-vs-PotatoLang tables,
with arm, sample, diagnostic, and fix columns appended. It also reports a deterministic
paired-by-task bootstrap percentile interval for the first-try pass-rate difference; repeated
samples are averaged within each task before resampling.

The checked-in B1 run can be summarized without rerunning the original paid model call:

```sh
python3 bench/agents/report.py \
  bench/agents/results/20261009-133232_sonnet-5.5_7fd1220730.jsonl
```

## Phase A elicitation (DESIGN-YUKON E4)

Arm `A0` replaces the spec with a 5-line description of Yukon (`brief` in `arms.json`); run it
with `--repairs 0` so only first drafts are collected. `phase_a.sh` runs the five Phase A models
(Sonnet 5.5, Haiku 5.5, GPT-6.1-Sol via Codex, DeepSeek V4 Pro and Kimi K3 via opencode) on the
20 dev tasks, 3 samples each, with a frozen copy of the `potato` binary:

```sh
PHASE_A_PAR=3 PHASE_A_JOBS=2 bench/agents/phase_a.sh            # -> results/phaseA/A0_<model>.jsonl
python3 bench/agents/desire_paths.py bench/agents/results/phaseA/A0_*.jsonl \
  --json bench/agents/results/phaseA/desire_paths.json \
  --md bench/agents/results/phaseA/desire_paths.md \
  --export bench/agents/results/phaseA/drafts
```

`desire_paths.py` finds foreign forms with its own lexical scanner (the phase-1 checker stops at
the first error), ranks them by share of drafts, applies LN §4 rule 1 with the 3% threshold, lists
API names Yukon lacks, and runs a "Python shadow" of each draft on the task tests (accepted forms
rewritten, `end` and `let`/`var` removed) to estimate logic correctness. `--export` writes every
draft as a `.ptl` file plus `index.jsonl`: the corpus for the F5, A1 and A3 acceptance tests.
`oc_wrap.py` adds opencode token usage from its local database. Re-run Phase A after F5 and after
F1 (DESIGN-YUKON E4); results go to `docs/research/desire-paths.md`.

## Phase B and release evidence (DESIGN-YUKON E5)

`phase_b.py` evaluates the held-out set with a frozen binary, three samples, and a
hard limit of two concurrent episodes. Run under `nice -n 10`; all temporary files
belong in `/root/.cache/ptl-targets/e5`. The complete setup and post-P5 performance
commands are in [the Yukon report](../../docs/research/bench-yukon.md).

The first evaluation is the one-shot result; F0/F1/F2 and diagnostic formatting
share that draft to isolate repair feedback. Exact equivalent conditions reuse
samples and record their source episode. Repair episodes allow three evaluations;
an automatic-fix recheck consumes one evaluation without another model call.
Native CLI/MCP ED and P-full episodes share a five-run budget. The native tool
server confines edits to the candidate, with no separate compiler-tool call cap.
Native interruptions retain the tested sources, pending edits and consumed runs;
a fresh confined CLI resumes that state. Infrastructure failures are excluded and
archived, and interrupted check-loop episodes resume their preserved draft.
Their known first-try outcomes remain in first-draft statistics; final outcomes
and tokens-to-solve use closed episodes with separate coverage counts.
Subsequent batches prefer different active models, and suspend a backend after
an infrastructure failure while continuing unaffected models. Provider errors
and unavailable arms never become invented 0%-pass measurements. While both
families have pending tasks, the scheduler reserves one worker for Claude/Codex
and one for OpenCode, retaining task order within each family. Send `SIGUSR1`
to the E5 harness PID to stop scheduling and finish the current episodes safely;
rerunning the same command resumes the matrix from saved attempts.

OpenCode native runs use its default Code Mode with the `potato_e5` MCP
namespace. Each episode has an isolated configuration and working directory;
no shared server or global user configuration is changed. Free-provider
one-shot runs retain the CLI tool definitions required by that service, but
abort at the first requested tool action and record a protocol failure.

`phase_b_verify.py` separately audits semantic traps, the eight planted ML bugs,
published fixes on corpus/Phase A copies, spec blocks, and interp/VM parity.
Run it after model evaluation stops so its two corpus workers do not exceed the
machine limit. `phase_b_report.py` computes task-paired bootstrap intervals and
writes the report and `results/phaseB/summary.json`. Missing evidence fails gates
closed; pre-P5 wall times are never used to claim language speed.
