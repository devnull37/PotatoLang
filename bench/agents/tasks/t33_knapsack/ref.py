import sys
d = sys.stdin.read().split()
n, W = int(d[0]), int(d[1])
it = [(int(d[2 + 2 * i]), int(d[3 + 2 * i])) for i in range(n)]
# best[i][c] = best value using items i..n-1 with capacity c (suffix DP enables lexicographic choice)
best = [[0] * (W + 1) for _ in range(n + 1)]
for i in range(n - 1, -1, -1):
    w, v = it[i]
    row, nxt = best[i], best[i + 1]
    for c in range(W + 1):
        row[c] = nxt[c]
        if w <= c and nxt[c - w] + v > row[c]:
            row[c] = nxt[c - w] + v
c = W; pick = []
for i in range(n):
    w, v = it[i]
    if w <= c and best[i + 1][c - w] + v == best[i][c]:
        pick.append(i + 1); c -= w
print(best[0][W])
print(" ".join(map(str, pick)))
