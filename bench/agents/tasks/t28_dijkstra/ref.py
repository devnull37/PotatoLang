import sys, heapq
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
adj = [[] for _ in range(n + 1)]
for i in range(m):
    u, v, w = int(d[2 + 3 * i]), int(d[3 + 3 * i]), int(d[4 + 3 * i])
    adj[u].append((v, w))
dist = [None] * (n + 1); dist[1] = 0
pq = [(0, 1)]
while pq:
    du, u = heapq.heappop(pq)
    if du > dist[u]:
        continue
    for v, w in adj[u]:
        if dist[v] is None or du + w < dist[v]:
            dist[v] = du + w; heapq.heappush(pq, (du + w, v))
for k in range(1, n + 1):
    print("INF" if dist[k] is None else dist[k])
