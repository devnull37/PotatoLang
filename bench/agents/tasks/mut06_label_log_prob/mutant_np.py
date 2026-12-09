import sys
import numpy as np
lines = sys.stdin.read().split("\n")
b, c = map(int, lines[0].split())
z = np.array([[float(t) for t in lines[1 + r].split()] for r in range(b)])
y = np.array([int(t) for t in lines[1 + b].split()])

def softmax(a):
    e = np.exp(a - a.max(axis=1, keepdims=True))
    return e / e.sum(axis=1, keepdims=True)
lp = np.log(softmax(z))
v = lp[np.arange(b), y]
for t in v:
    print(f"{t:.4f}")
print(f"total {np.sum(v):.4f}")
