import sys
from collections import deque
lines = sys.stdin.read().split()
R, C = int(lines[0]), int(lines[1]); g = lines[2:2 + R]
seen = [[False] * C for _ in range(R)]; cnt = 0; best = 0
for i in range(R):
    for j in range(C):
        if g[i][j] == "#" and not seen[i][j]:
            cnt += 1; seen[i][j] = True; q = deque([(i, j)]); a = 0
            while q:
                x, y = q.popleft(); a += 1
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    u, v = x + dx, y + dy
                    if 0 <= u < R and 0 <= v < C and g[u][v] == "#" and not seen[u][v]:
                        seen[u][v] = True; q.append((u, v))
            best = max(best, a)
print(cnt, best)
