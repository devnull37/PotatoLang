import sys
import numpy as np
lines = sys.stdin.read().split("\n")
n, f = map(int, lines[0].split())

def matrix(start, count):
    return np.array([[float(t) for t in lines[start + r].split()] for r in range(count)])

x = matrix(1, n)
w = np.array([float(t) for t in lines[1 + n].split()])
o = matrix(2 + n, n)                     # one offset per line: (N, 1)
s = x @ w + o[:, 0]
k = int(np.argmax(s))
print("best", k)
print(f"top {s.flat[k]:.4f}")
print(f"total {np.sum(s):.4f}")
