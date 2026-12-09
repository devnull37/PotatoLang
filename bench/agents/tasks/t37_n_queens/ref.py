import sys
d = sys.stdin.read().split()
for n in map(int, d[1:1 + int(d[0])]):
    cols = []; count = 0; first = None
    def go(r, used, d1, d2):
        global count, first
        if r == n:
            count += 1
            if first is None: first = list(cols)
            return
        for c in range(n):
            if c not in used and (r - c) not in d1 and (r + c) not in d2:
                cols.append(c + 1)
                go(r + 1, used | {c}, d1 | {r - c}, d2 | {r + c})
                cols.pop()
    go(0, frozenset(), frozenset(), frozenset())
    print(" ".join(map(str, [count] + (first or []))))
