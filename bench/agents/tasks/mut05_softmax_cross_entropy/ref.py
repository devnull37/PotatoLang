import sys, math
d = sys.stdin.read().split()
b, c = int(d[0]), int(d[1])
v = [float(t) for t in d[2:2 + b * c]]
y = [int(t) for t in d[2 + b * c:2 + b * c + b]]
tot = 0.0
for r in range(b):
    z = v[r * c:(r + 1) * c]
    m = max(z)
    tot += m + math.log(sum(math.exp(t - m) for t in z)) - z[y[r]]
print(f"loss {tot / b:.4f}")
