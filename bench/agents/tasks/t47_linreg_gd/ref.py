import sys
d = sys.stdin.read().split()
n, lr, e = int(d[0]), float(d[1]), int(d[2])
xs = [float(d[3 + 2 * i]) for i in range(n)]; ys = [float(d[4 + 2 * i]) for i in range(n)]
w = b = 0.0
for _ in range(e):
    dw = db = 0.0
    for x, y in zip(xs, ys):
        r = w * x + b - y; dw += r * x; db += r
    w, b = w - lr * (2 / n) * dw, b - lr * (2 / n) * db
mse = sum((w * x + b - y) ** 2 for x, y in zip(xs, ys)) / n
print(f"w {w:.4f}")
print(f"b {b:.4f}")
print(f"mse {mse:.4f}")
