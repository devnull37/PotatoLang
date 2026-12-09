import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
words = lines[1].split() if n else []
g = {}
for w in words:
    g.setdefault("".join(sorted(w)), []).append(w)
groups = [sorted(v) for v in g.values()]
groups.sort(key=lambda v: (-len(v), v[0]))
for v in groups:
    print(" ".join(v))
