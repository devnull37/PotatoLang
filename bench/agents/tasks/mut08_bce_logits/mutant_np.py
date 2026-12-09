import sys
import numpy as np
lines = sys.stdin.read().split("\n")
n = int(lines[0])
z = np.array([float(t) for t in lines[1].split()])
y = np.array([float(t) for t in lines[2].split()])
p = 1 / (1 + np.exp(-z))
loss = -np.mean(y * np.log(p) + (1 - y) * np.log(1 - p))
print(f"loss {loss:.4f}")
