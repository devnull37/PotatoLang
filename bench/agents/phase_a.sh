#!/usr/bin/env bash
# Phase A elicitation (DESIGN-YUKON E4): first drafts from 5 models on the 20 dev tasks,
# arm A0 (5-line description, no spec), no repair rounds.
#
#   bench/agents/phase_a.sh [OUTDIR] [REPEAT] [TASKS]
#
# Defaults: OUTDIR=bench/agents/results/phaseA, REPEAT=3, TASKS=the 20 ids in sets/dev.txt.
# Concurrency: PHASE_A_JOBS per model (default 2), PHASE_A_PAR models at a time (default 2).
# Then: python3 bench/agents/desire_paths.py OUTDIR/*.jsonl
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="${1:-$HERE/results/phaseA}"
REPEAT="${2:-3}"
TASKS="${3:-$(grep -v '^#' "$HERE/sets/dev.txt" | grep . | paste -sd, -)}"
JOBS="${PHASE_A_JOBS:-2}"
PAR="${PHASE_A_PAR:-2}"
mkdir -p "$OUT"

# Freeze the checker for the whole run: other work packages rebuild potato meanwhile.
SNAP="${POTATO_BIN:-}"
if [ -z "$SNAP" ]; then
  SNAP="$(mktemp -d /tmp/phaseA_potato.XXXX)/potato"
  cp "$HERE/../../potato_lang/target/release/potato" "$SNAP"
fi
export POTATO_BIN="$SNAP"
sha256sum "$SNAP" | cut -c1-16 > "$OUT/potato.sha256"

CLAUDE_FLAGS='--output-format json --tools "" --strict-mcp-config --setting-sources "" --disable-slash-commands'
declare -A CMD=(
  [sonnet-5.5]="claude -p $CLAUDE_FLAGS --model claude-sonnet-5-5"
  [haiku-5.5]="claude -p $CLAUDE_FLAGS --model claude-haiku-5-5"
  [gpt-6.1-sol]="codex exec --json --skip-git-repo-check --model gpt-6.1-sol -s read-only -o {output_file} -"
  [deepseek-v4-pro]="python3 $HERE/oc_wrap.py opencode-go/deepseek-v4-pro {prompt_file}"
  [kimi-k3]="python3 $HERE/oc_wrap.py opencode-go/kimi-k3 {prompt_file}"
)
MODELS="${PHASE_A_MODELS:-sonnet-5.5 haiku-5.5 gpt-6.1-sol deepseek-v4-pro kimi-k3}"

run_one() {
  local m="$1"
  BENCH_CMD="${CMD[$m]}" BENCH_MODEL_NAME="$m" BENCH_MODEL_TIMEOUT=600 \
    python3 "$HERE/runner.py" --lang ptl --model cmd --arm A0 --repairs 0 \
      --tasks "$TASKS" --repeat "$REPEAT" --jobs "$JOBS" --keep \
      --out "$OUT/A0_${m}.jsonl" > "$OUT/A0_${m}.log" 2>&1
  echo "done $m"
}

n=0
for m in $MODELS; do
  run_one "$m" &
  n=$((n + 1))
  if [ "$n" -ge "$PAR" ]; then wait -n; n=$((n - 1)); fi
done
wait
