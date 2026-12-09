import sys
from collections import deque
d = sys.stdin.read().split()
N, Q = int(d[0]), int(d[1])
for k in range(Q):
    r1, c1, r2, c2 = (int(x) for x in d[2 + 4 * k: 6 + 4 * k])
    dist = {(r1, c1): 0}; q = deque([(r1, c1)])
    while q and (r2, c2) not in dist:
        x, y = q.popleft()
        for dx, dy in ((1, 2), (2, 1), (-1, 2), (-2, 1), (1, -2), (2, -1), (-1, -2), (-2, -1)):
            u, v = x + dx, y + dy
            if 0 <= u < N and 0 <= v < N and (u, v) not in dist:
                dist[(u, v)] = dist[(x, y)] + 1; q.append((u, v))
    print(dist.get((r2, c2), -1))
