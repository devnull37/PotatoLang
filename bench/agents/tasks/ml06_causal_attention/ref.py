import sys, math
d = sys.stdin.read().split()
t, dk = int(d[0]), int(d[1])
v = [float(x) for x in d[2:]]
rows = [v[r * dk:(r + 1) * dk] for r in range(3 * t)]
q, k, vv = rows[:t], rows[t:2 * t], rows[2 * t:]
for i in range(t):
    s = [sum(a * b for a, b in zip(q[i], k[j])) / math.sqrt(dk) for j in range(i + 1)]
    m = max(s)
    e = [math.exp(x - m) for x in s]
    z = sum(e)
    print(" ".join(f"{sum(e[j] / z * vv[j][c] for j in range(i + 1)):.4f}" for c in range(dk)))
