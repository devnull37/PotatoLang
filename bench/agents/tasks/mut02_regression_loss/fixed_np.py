import sys
import numpy as np
lines = sys.stdin.read().split("\n")
n, f = map(int, lines[0].split())
w = np.array([[float(lines[1 + k])] for k in range(f)])     # one weight per line: (F, 1)
bias = float(lines[1 + f])
data = np.array([[float(t) for t in lines[2 + f + r].split()] for r in range(n)])
x, y = data[:, :f], data[:, f]
err = (x @ w)[:, 0] + bias - y
print(f"mse {np.mean(err ** 2):.4f}")
print(f"mae {np.mean(np.abs(err)):.4f}")
