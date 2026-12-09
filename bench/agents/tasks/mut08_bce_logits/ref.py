import sys, math
d = sys.stdin.read().split()
n = int(d[0])
z = [float(t) for t in d[1:1 + n]]
y = [float(t) for t in d[1 + n:1 + 2 * n]]
tot = sum(max(a, 0.0) - a * b + math.log1p(math.exp(-abs(a))) for a, b in zip(z, y))
print(f"loss {tot / n:.4f}")
