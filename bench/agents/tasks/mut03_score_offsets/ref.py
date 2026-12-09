import sys
d = sys.stdin.read().split()
n, f = int(d[0]), int(d[1])
v = [float(t) for t in d[2:]]
x = [v[i * f:(i + 1) * f] for i in range(n)]
w = v[n * f:n * f + f]
o = v[n * f + f:n * f + f + n]
s = [sum(a * b for a, b in zip(x[i], w)) + o[i] for i in range(n)]
k = max(range(n), key=lambda i: s[i])
print("best", k)
print(f"top {s[k]:.4f}")
print(f"total {sum(s):.4f}")
