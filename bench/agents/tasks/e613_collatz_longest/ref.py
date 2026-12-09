import sys
d = sys.stdin.read().split()
q = int(d[0]); qs = [int(x) for x in d[1:1 + q]]
top = max(qs) if qs else 1
best = [(0, 0)] * (top + 1)
b = (1, 1)
for n in range(1, top + 1):
    x, c = n, 1
    while x != 1:
        x = x // 2 if x % 2 == 0 else 3 * x + 1
        c += 1
    if c > b[1]:
        b = (n, c)
    best[n] = b
for n in qs:
    print(best[n][0], best[n][1])
