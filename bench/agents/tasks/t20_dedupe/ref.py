import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
c = {}
for w in lines[1:1 + n]:
    c[w] = c.get(w, 0) + 1
for w, k in c.items():
    print(w, k)
