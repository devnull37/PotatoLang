import numpy as np
rng = np.random.default_rng(5)
for n in range(2, 11):
    for trial in range(4):
        a = rng.integers(-9, 10, (n, n)).astype(float)
        b = rng.integers(-9, 10, n).astype(float)
        try:
            print(n, repr(float(np.linalg.det(a))), np.linalg.solve(a, b).tolist()[:2], np.linalg.inv(a)[0].tolist()[:2])
        except np.linalg.LinAlgError as e:
            print(n, e)
for n in [3, 4, 5, 6]:
    a = np.arange(n * n).reshape(n, n) + 1
    print(repr(float(np.linalg.det(a))), np.linalg.slogdet(a))
    a = rng.standard_normal((n, n))
    print(repr(float(np.linalg.det(a))), np.linalg.inv(a)[0].tolist(), np.linalg.solve(a, a[:, 0]).tolist())
