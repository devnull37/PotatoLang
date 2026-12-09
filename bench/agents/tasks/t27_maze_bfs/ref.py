import sys
from collections import deque
lines = sys.stdin.read().split("\n")
r, c = map(int, lines[0].split())
g = lines[1:1 + r]
for i in range(r):
    for j in range(c):
        if g[i][j] == "S": s = (i, j)
        if g[i][j] == "E": e = (i, j)
dist = {s: 0}; q = deque([s])
while q:
    i, j = q.popleft()
    if (i, j) == e:
        break
    for di, dj in ((1, 0), (-1, 0), (0, 1), (0, -1)):
        ni, nj = i + di, j + dj
        if 0 <= ni < r and 0 <= nj < c and g[ni][nj] != "#" and (ni, nj) not in dist:
            dist[(ni, nj)] = dist[(i, j)] + 1; q.append((ni, nj))
print(dist.get(e, -1))
