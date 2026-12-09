import sys, math
d = sys.stdin.read().split()
b, dd, eps = int(d[0]), int(d[1]), float(d[2])
v = [float(t) for t in d[3:]]
gamma, beta = v[:dd], v[dd:2 * dd]
for r in range(b):
    x = v[2 * dd + r * dd:2 * dd + (r + 1) * dd]
    m = sum(x) / dd
    var = sum((t - m) ** 2 for t in x) / dd
    s = math.sqrt(var + eps)
    print(" ".join(f"{(t - m) / s * g + be:.4f}" if s > 0 else f"{be:.4f}" for t, g, be in zip(x, gamma, beta)))
