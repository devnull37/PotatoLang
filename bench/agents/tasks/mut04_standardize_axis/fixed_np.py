import sys
import numpy as np
lines = sys.stdin.read().split("\n")
n, f = map(int, lines[0].split())
x = np.array([[float(t) for t in lines[1 + r].split()] for r in range(n)])
z = (x - x.mean(axis=0)) / np.sqrt(x.var(axis=0) + 1e-8)
for row in z:
    print(" ".join(f"{v:.4f}" for v in row))
