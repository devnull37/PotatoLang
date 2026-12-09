import sys, heapq
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
adj = [[] for _ in range(n + 1)]; indeg = [0] * (n + 1)
for i in range(m):
    a, b = int(d[2 + 2 * i]), int(d[3 + 2 * i])
    adj[a].append(b); indeg[b] += 1
h = [k for k in range(1, n + 1) if indeg[k] == 0]
heapq.heapify(h); out = []
while h:
    u = heapq.heappop(h); out.append(u)
    for v in adj[u]:
        indeg[v] -= 1
        if indeg[v] == 0:
            heapq.heappush(h, v)
print(" ".join(map(str, out)) if len(out) == n else "CYCLE")
