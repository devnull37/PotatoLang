import sys
d = sys.stdin.read().split()
k, a = int(d[0]), int(d[1])
coins = list(map(int, d[2:2 + k]))
MOD = 10 ** 9 + 7
ways = [0] * (a + 1); ways[0] = 1
INF = float("inf"); mn = [INF] * (a + 1); mn[0] = 0
for c in coins:
    for x in range(c, a + 1):
        ways[x] = (ways[x] + ways[x - c]) % MOD
        if mn[x - c] + 1 < mn[x]:
            mn[x] = mn[x - c] + 1
print("ways", ways[a])
print("min", -1 if mn[a] == INF else mn[a])
