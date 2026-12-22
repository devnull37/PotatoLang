import numpy as np, json, math
a = np.array([1.5, 2.5, 3.0])
x = a[0]
n = np.arange(3)[2]
print(x, repr(x), f"{x:.3f}", f"{n:03d}", f"{x}", "{:>8}".format(x), str(n))
print(isinstance(x, float), isinstance(x, np.floating), isinstance(n, int), isinstance(n, np.integer), isinstance(a, np.ndarray), isinstance(x, np.ndarray), isinstance(x, np.generic))
print(math.sqrt(x), math.floor(x), int(x), float(n), round(x), round(x, 1), abs(-n), hash(n) == hash(2), {n: 1}[2], [10, 20, 30][n], "abc"[n])
print(x > 1, type(x > 1).__name__, bool(x), x == 1.5, x != 1.5, n < 1, x + n, n * 2, n / 2, n // 2, n % 2, n ** 2, -x, x.item(), type(x.item()).__name__)
try:
    json.dumps({"a": np.int64(1)})
except TypeError as e:
    print(e)
print(json.dumps({"a": np.float64(1.5), "b": a.tolist()}))
try:
    json.dumps(a)
except TypeError as e:
    print(e)
for bad in [lambda: np.ones((2,)) + np.ones((3,)), lambda: np.arange(6).reshape(4, 2), lambda: a[5], lambda: np.arange(6).reshape(2, 3)[0, 3],
            lambda: np.concatenate([np.ones((2, 2)), np.ones((3, 3))]), lambda: np.zeros((2, 3)) @ np.zeros((2, 3)), lambda: int(a), lambda: bool(a),
            lambda: np.zeros(3)[np.array([True, False])], lambda: np.linalg.inv(np.zeros((2, 3))), lambda: np.array([1, 2]).reshape(-1, -1),
            lambda: np.array([[1, 2], [3]]), lambda: a.sum(axis=1), lambda: np.stack([np.ones(2), np.ones(3)]), lambda: np.int8(200), lambda: np.array([1, 2], dtype=np.int8) + 1000,
            lambda: np.arange(3).astype("nope"), lambda: np.ones(3)[1.5], lambda: np.array("a") + 1, lambda: np.split(np.arange(5), 2), lambda: np.full((2, 2), [1, 2, 3])]:
    try:
        r = bad()
        print("ok", r)
    except Exception as e:
        print(type(e).__name__, e)
print(np.array([0.1, 0.2, 0.3]).sum(), np.float64(0.1) + 0.2, np.float32(0.1), np.float32(0.1) * 3, repr(np.float32(0.1)), np.float64(1e20), np.float64(1e-7), np.float64(123456789.0))
print(np.int64(5).dtype, np.float32(1).itemsize, np.dtype("float64"), repr(np.dtype(int)), np.dtype("int32") == np.int32, a.dtype == float, a.dtype.name, a.dtype.kind)
print(np.iinfo(np.int32).max, np.iinfo("int64").min, np.finfo(float).eps, np.finfo(np.float32).max)
print(np.pi, np.e, np.inf, -np.inf, np.nan, np.nan == np.nan, np.isnan(np.nan))
print(x.round(), np.round(2.5), np.round(-0.5), x.astype(int), n.astype(float), x.is_integer(), np.float64(2).is_integer(), n.bit_length() if False else 2)
print(sorted([np.float64(3), np.float64(1)]), max(np.arange(4)), min(a), sum(np.arange(10)), list(np.arange(3)))
d = {}
for v in np.array([1, 2, 1, 3, 1]):
    d[v] = d.get(v, 0) + 1
print(d)
print(set(np.array([3, 1, 3])), np.unique([3, 1, 3]).tolist(), tuple(np.array([1, 2])))
with np.errstate(all="ignore"):
    vals = [np.float64(2.5), np.int64(7), np.float64(0.0), np.int64(0), np.float64("nan"), np.int64(2**62), 3, -1.5, 0]
    for p in vals:
        for q in vals:
            if isinstance(p, (int, float)) and not isinstance(p, np.generic) and not isinstance(q, np.generic):
                continue
            print(repr(p + q), repr(p - q), repr(p * q), repr(p / q), repr(p < q), repr(p >= q), repr(p == q), repr(p != q))
