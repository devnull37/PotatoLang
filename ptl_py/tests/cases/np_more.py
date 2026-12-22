import numpy as np
a = np.array([3, 1, 2, 1])
b = np.array([1, 4, 2, 0])
print(np.lexsort((b, a)), np.searchsorted(a, 2, sorter=np.argsort(a)), np.take_along_axis(np.arange(6).reshape(2, 3), np.array([[2], [0]]), axis=1))
x, y = np.meshgrid([1, 2, 3], [4, 5], indexing="ij")
print(x, y, np.dstack([a, b]).shape, np.split(np.arange(10), [3, 7]), np.broadcast_arrays(np.arange(3), np.arange(2)[:, None]))
m = np.arange(6.0).reshape(2, 3)
print(np.zeros_like(m), np.ones_like(a), np.full_like(m, 7), np.empty_like(m).shape, np.full_like(a, 2.7), np.zeros_like(m, dtype=bool))
rs = np.random.RandomState(5)
print(rs.random_sample(3), rs.choice(10, 4, replace=False, p=np.ones(10) / 10))
g = np.arange(12).reshape(4, 3)
rs.shuffle(g)
print(g)
rng = np.random.default_rng([1, 2, 3])
print(rng.integers(1, 6, 6, endpoint=True), rng.choice(8, 4, replace=False, p=np.arange(1, 9) / 36), rng.random((2, 2)), rng.integers(-5, 5, (2, 3)), rng.standard_normal((2, 3)))
print(rng.choice([1.5, 2.5, 3.5], 5), rng.permutation(np.arange(6).reshape(3, 2)), rng.integers(0, 2**40, 3), rng.integers(100, size=3, dtype=np.int32))
print(np.fft.irfft(np.fft.rfft([1.0, 2, 3, 4])).round(8), np.abs(np.fft.fft(np.arange(8))).round(6))
n = np.array([[2.0, 1.0], [0.0, 3.0]])
w, v = np.linalg.eig(n)
print(w, v)
q, r = np.linalg.qr(np.array([[1.0, 2], [3, 4], [5, 6]]))
print(np.abs(q).round(6), np.abs(r).round(6))
u, s, vt = np.linalg.svd(np.arange(6.0).reshape(2, 3), full_matrices=False)
print(s.round(6), np.allclose(u @ np.diag(s) @ vt, np.arange(6).reshape(2, 3)))
print(np.linalg.pinv([[1.0, 2], [2, 4]]).round(8), np.linalg.matrix_rank([[1, 2], [2, 4]]), round(float(np.linalg.cond(n)), 8), np.linalg.slogdet(n))
print(np.nanargmax([1, np.nan, 5]), np.percentile([1, 2, 3, 4], 40, method="lower"), np.percentile([1, 2, 3, 4], 40, method="nearest"), np.quantile([1, 2, 3, 4], [0.1, 0.9]))
print(np.histogram([1, 2, 2, 5], bins=3, range=(0, 6)), np.histogram([1, 2, 2, 5], bins=2, density=True), np.bincount([0, 1, 1], weights=[0.5, 1, 2], minlength=4))
print(np.polyfit([0, 1, 2, 3, 4], [1, 2, 5, 10, 17], 2).round(6), np.interp([0, 5], [1, 2], [3, 4], left=-1, right=-2), np.digitize([1, 2, 3], [1, 2, 3], right=True))
print(np.unique(np.array([[1, 2], [1, 2], [0, 5]]), axis=0), np.average([1, 2, 3], weights=[1, 2, 3], returned=True), np.cumsum([1, 2], dtype=float), np.prod([2, 3], dtype=np.float64), np.mean([True, True, False]), np.around([123, 456], -1))
np.set_printoptions(suppress=True)
print(np.array([1e-10, 1.5, 100.25]), np.array([0.000001, 123456.0]))
np.set_printoptions(suppress=False)
print(np.iinfo(np.int8), np.finfo(np.float64).max, np.iinfo(np.uint8).max, np.finfo(float).tiny)
try:
    np.sum(a, axis=3)
except np.exceptions.AxisError as e:
    print("axis", e)
except Exception as e:
    print(type(e).__name__, e)
np.testing.assert_array_equal([1, 2], [1, 2])
np.testing.assert_allclose([1.0], [1.0 + 1e-9])
try:
    np.testing.assert_array_equal([1, 2], [1, 3])
except AssertionError:
    print("assert failed")
with np.errstate(all="ignore"):
    print(np.log(0), np.array([1.0]) / 0, np.sqrt(-1.0))
print(np.tensordot(np.arange(8).reshape(2, 2, 2), np.arange(4).reshape(2, 2)), np.einsum("ijk,kl->ijl", np.arange(8).reshape(2, 2, 2), np.eye(2, dtype=int)), np.einsum("...i,i", np.arange(6).reshape(2, 3), [1, 0, 1]))
print(np.linalg.norm([[1, 2], [3, 4]], axis=1), np.linalg.norm([3, 4], ord=1), np.linalg.norm([[1, 2], [3, 4]], ord="fro"), np.linalg.matrix_power([[1, 1], [1, 0]], 10))
words = np.array(["b", "a", "c"])
print(np.sort(words), words == "a", np.where(words == "a", "yes", "no"), words.dtype, repr(np.char.upper(words)) if hasattr(np, "char") else "")
ob = np.array([[1, "a"], [2.5, None]], dtype=object)
print(ob, ob.shape, ob[0])
print(np.array([1, 2, 3]).tolist(), np.float64(2.0).as_integer_ratio(), int(np.array([5])[0]), np.arange(3).sum().item(), np.ptp([3, 9, 1]))
print(f"{np.array([1.5, 2.0])}", "{}".format(np.arange(3)), "%s %r" % (np.arange(2), np.float64(1.5)), "%.2f" % np.float64(3.14159), "%d" % np.int64(4))

# object arrays hold any value; scalar conversion needs a 0-d array
box = np.empty(3, dtype=object)
print(box, np.zeros(2, dtype=object), np.empty_like(box))
box[0] = [1, 2]
box[1] = (3,)
box[2] = np.arange(3)
print(repr(box[0]), box[1], repr(box[2]))
pair = np.array([[1, 2], [3]], dtype=object)
pair[0] = [9, 9, 9]
print(pair, repr(pair), pair.shape)
for value in (np.array(2.5), np.array([1.5]), np.array([[3]])):
    for convert in (float, int, lambda x: [1, 2, 3, 4][x], lambda x: f"{x:.2f}", lambda x: x.item()):
        try:
            print(convert(value), end="; ")
        except TypeError as e:
            print(e, end="; ")
    print()
