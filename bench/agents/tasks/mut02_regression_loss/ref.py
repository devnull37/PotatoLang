import sys
d = sys.stdin.read().split()
n, f = int(d[0]), int(d[1])
w = [float(t) for t in d[2:2 + f]]
bias = float(d[2 + f])
v = [float(t) for t in d[3 + f:]]
errs = []
for r in range(n):
    row = v[r * (f + 1):(r + 1) * (f + 1)]
    errs.append(sum(a * c for a, c in zip(row[:f], w)) + bias - row[f])
print(f"mse {sum(e * e for e in errs) / n:.4f}")
print(f"mae {sum(abs(e) for e in errs) / n:.4f}")
