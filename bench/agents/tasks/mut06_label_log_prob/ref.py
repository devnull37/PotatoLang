import sys, math
d = sys.stdin.read().split()
b, c = int(d[0]), int(d[1])
v = [float(t) for t in d[2:2 + b * c]]
y = [int(t) for t in d[2 + b * c:2 + b * c + b]]
tot = 0.0
for r in range(b):
    z = v[r * c:(r + 1) * c]
    m = max(z)
    lp = z[y[r]] - m - math.log(sum(math.exp(t - m) for t in z))
    print(f"{lp:.4f}")
    tot += lp
print(f"total {tot:.4f}")
