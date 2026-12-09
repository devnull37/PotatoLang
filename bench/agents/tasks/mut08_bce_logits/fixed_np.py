import sys
import numpy as np
lines = sys.stdin.read().split("\n")
n = int(lines[0])
z = np.array([float(t) for t in lines[1].split()])
y = np.array([float(t) for t in lines[2].split()])
loss = np.mean(np.maximum(z, 0) - z * y + np.log1p(np.exp(-np.abs(z))))
print(f"loss {loss:.4f}")
