# Python + NumPy tensors: a 64x64 network layer, statistics and a small class.
# Runs in the sandbox on PotatoLang's SIMD tensors (no CPython, no NumPy install).
import numpy as np
import statistics

class Layer:
    def __init__(self, n: int, seed: int):
        np.random.seed(seed)
        self.w = np.random.randn(n, n) * 0.1
        self.calls = 0

    def forward(self, x):
        self.calls += 1
        return np.maximum(x @ self.w, 0.0)

x = np.ones((64, 64))
layer = Layer(64, 7)
h = layer.forward(x)
h = layer.forward(h)
print("calls:", layer.calls, "shape:", h.shape)
print("mean:", round(float(np.mean(h)), 4), "max:", round(float(np.max(h)), 4))

col_means = [float(np.mean(h[:, j])) for j in range(8)]
print("first column means:", [round(m, 3) for m in col_means])
print("median of those:", round(statistics.median(col_means), 3))
{"mean": round(float(np.mean(h)), 4), "calls": layer.calls}
