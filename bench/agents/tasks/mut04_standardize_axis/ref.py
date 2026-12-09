import sys, math
d = sys.stdin.read().split()
n, f = int(d[0]), int(d[1])
v = [float(t) for t in d[2:]]
x = [v[i * f:(i + 1) * f] for i in range(n)]
mu = [sum(x[i][j] for i in range(n)) / n for j in range(f)]
sd = [math.sqrt(sum((x[i][j] - mu[j]) ** 2 for i in range(n)) / n + 1e-8) for j in range(f)]
for i in range(n):
    print(" ".join(f"{(x[i][j] - mu[j]) / sd[j]:.4f}" for j in range(f)))
