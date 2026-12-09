import sys
d = sys.stdin.read().split()
nb, ni, no = int(d[0]), int(d[1]), int(d[2])
v = [float(t) for t in d[3:]]
w = [v[o * ni:(o + 1) * ni] for o in range(no)]
b = v[no * ni:no * ni + no]
p = no * ni + no
for r in range(nb):
    x = v[p + r * ni:p + (r + 1) * ni]
    print(" ".join(f"{sum(a * c for a, c in zip(x, w[o])) + b[o]:.4f}" for o in range(no)))
