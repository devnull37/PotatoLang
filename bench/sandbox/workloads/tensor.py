# 64x64 matrix scoring with NumPy syntax (built-in SIMD tensors in the sandbox).
import numpy as np

a = np.arange(4096).astype(np.float64).reshape((64, 64)) * 0.001
b = np.arange(4096).astype(np.float64).reshape((64, 64)) * 0.002
c = a @ b
c = c / np.max(np.abs(c))
print(round(float(np.mean(c)), 6))
