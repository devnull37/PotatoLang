# One small agent-style script; the benchmark runs 100 copies of it.
def score(n: int) -> int:
    total = 0
    for i in range(n):
        total += (i * 31) % 17
    return total

words = "the quick brown fish jumps over the lazy potato".split()
counts = {}
for w in words:
    counts[w] = counts.get(w, 0) + 1
print(score(20000), len(counts))
