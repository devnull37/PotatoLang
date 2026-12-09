import sys, re
lines = sys.stdin.read().split("\n")
k = int(lines[0]); n = int(lines[1])
counts = {}
for line in lines[2:2 + n]:
    for w in re.findall(r"[A-Za-z]+", line):
        w = w.lower()
        counts[w] = counts.get(w, 0) + 1
for w, c in sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))[:k]:
    print(w, c)
