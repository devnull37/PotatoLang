import sys, math
d = sys.stdin.read().split()
n, f, lr, e = int(d[0]), int(d[1]), float(d[2]), int(d[3])
rows = [[float(t) for t in d[4 + r * (f + 1):4 + (r + 1) * (f + 1)]] for r in range(n)]
xs = [r[:f] for r in rows]; ys = [r[f] for r in rows]
def sig(z):
    return 1 / (1 + math.exp(-z)) if z >= 0 else math.exp(z) / (1 + math.exp(z))
def softplus(z):
    return max(z, 0.0) + math.log1p(math.exp(-abs(z)))
w = [0.0] * f; b = 0.0
for _ in range(e):
    gw = [0.0] * f; gb = 0.0
    for x, y in zip(xs, ys):
        r = sig(sum(a * c for a, c in zip(w, x)) + b) - y
        for j in range(f):
            gw[j] += r * x[j]
        gb += r
    w = [w[j] - lr * gw[j] / n for j in range(f)]
    b -= lr * gb / n
loss = sum(softplus(z) - y * z for z, y in ((sum(a * c for a, c in zip(w, x)) + b, y) for x, y in zip(xs, ys))) / n
print("w " + " ".join(f"{v:.4f}" for v in w))
print(f"b {b:.4f}")
print(f"loss {loss:.4f}")
