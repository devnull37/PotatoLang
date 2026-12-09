import sys
import numpy as np
lines = sys.stdin.read().split("\n")
b, c = map(int, lines[0].split())
z = np.array([[float(t) for t in lines[1 + r].split()] for r in range(b)])
e = np.exp(z - z.max(axis=1, keepdims=True))
p = e / e.sum(axis=1, keepdims=True)
for row in p:
    print(" ".join(f"{v:.4f}" for v in row))
