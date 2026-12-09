import sys, math
d = sys.stdin.read().split()
b, c = int(d[0]), int(d[1])
v = [float(t) for t in d[2:2 + b * c]]
for r in range(b):
    z = v[r * c:(r + 1) * c]
    m = max(z)
    e = [math.exp(t - m) for t in z]
    s = sum(e)
    print(" ".join(f"{t / s:.4f}" for t in e))
