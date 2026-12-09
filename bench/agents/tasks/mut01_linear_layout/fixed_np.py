import sys
import numpy as np
lines = sys.stdin.read().split("\n")
nb, n_in, n_out = map(int, lines[0].split())
w = np.array([[float(t) for t in lines[1 + r].split()] for r in range(n_out)])
b = np.array([float(t) for t in lines[1 + n_out].split()])
x = np.array([[float(t) for t in lines[2 + n_out + r].split()] for r in range(nb)])
y = x @ w.T + b
for row in y:
    print(" ".join(f"{v:.4f}" for v in row))
