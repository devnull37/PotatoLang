# Agent benchmark (100 episodes from 1 file(s))

| model      | lang   | episodes | first-try pass | final pass  | rounds (mean) | rounds to pass | prompt tok | completion tok | 1st-try compl tok | latency med s | run s med | first-try failures    |
|------------|--------|----------|----------------|-------------|---------------|----------------|------------|----------------|-------------------|---------------|-----------|-----------------------|
| sonnet-5.5 | ptl    | 50       |  72.0% (36)    | 100.0% (50) | 1.32          | 1.32           | 38,439     | 1,017          | 813               | 12.4          | 0.021     | compile 12, runtime 2 |
| sonnet-5.5 | python | 50       | 100.0% (50)    | 100.0% (50) | 1.00          | 1.00           | 26,400     | 362            | 362               | 7.8           | 0.128     | -                     |

## Python vs PotatoLang (paired by task, per model)

| model      | tasks | py first | ptl first | py final | ptl final | py tokens/ep | ptl tokens/ep | solved in both |
|------------|-------|----------|-----------|----------|-----------|--------------|---------------|----------------|
| sonnet-5.5 | 50    | 100.0%   | 72.0%     | 100.0%   | 100.0%    | 26,762       | 39,456        | 50             |

## Notes (orchestrator)
- Model: Claude Sonnet 5.5 via `claude -p`, phase-1 ptl2 (tree-walking interpreter), up to 3 repair rounds.
- ptl first-try failures: 12 compile errors, 2 runtime errors; all repaired (100% final).
- ptl programs are ~2.2x longer than Python on first try (813 vs 362 completion tokens): missing compact built-ins (maps, split/format helpers).
- ptl runtime median 0.021 s vs Python 0.128 s.
- TODO for the harness: store diagnostics (codes/messages) of every attempt and the first-attempt code.
