import sys
sys.setrecursionlimit(10000)
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
p = list(range(n + 1))
def find(x):
    while p[x] != x:
        p[x] = p[p[x]]; x = p[x]
    return x
idx = 2
for _ in range(m):
    a, b = find(int(d[idx])), find(int(d[idx + 1])); idx += 2
    if a != b:
        p[a] = b
q = int(d[idx]); idx += 1
sizes = {}
for k in range(1, n + 1):
    r = find(k); sizes[r] = sizes.get(r, 0) + 1
print("circles", len(sizes))
print("largest", max(sizes.values()))
for _ in range(q):
    x, y = int(d[idx]), int(d[idx + 1]); idx += 2
    print("yes" if find(x) == find(y) else "no")
