import sys, math
d = sys.stdin.read().split()
n, f, lr, e = int(d[0]), int(d[1]), float(d[2]), int(d[3])
rows = [[float(t) for t in d[4 + r * (f + 1):4 + (r + 1) * (f + 1)]] for r in range(n)]
xs = [r[:f] for r in rows]; ys = [r[f] for r in rows]
w = [0.0] * f; m = [0.0] * f; v = [0.0] * f
b1, b2, eps = 0.9, 0.999, 1e-8
for t in range(1, e + 1):
    g = [0.0] * f
    for x, y in zip(xs, ys):
        r = sum(a * b for a, b in zip(x, w)) - y
        for j in range(f):
            g[j] += 2 * r * x[j] / n
    for j in range(f):
        m[j] = b1 * m[j] + (1 - b1) * g[j]
        v[j] = b2 * v[j] + (1 - b2) * g[j] * g[j]
        mh = m[j] / (1 - b1 ** t); vh = v[j] / (1 - b2 ** t)
        w[j] -= lr * mh / (math.sqrt(vh) + eps)
loss = sum((sum(a * b for a, b in zip(x, w)) - y) ** 2 for x, y in zip(xs, ys)) / n
print("w " + " ".join(f"{x:.4f}" for x in w))
print(f"loss {loss:.4f}")
