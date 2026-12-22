import numpy as np
a = np.arange(24).reshape(2, 3, 4)
print(a[0, ..., 1], a[..., -1], a[:, None, 1].shape, a[1, :, ::2])
print(a[[1, 0], [2, 1]], a[:, [2, 0]].shape, a[[0, 1], :, [1, 2]])
print(a[a % 5 == 0], a[np.array([True, False])].shape)
b = np.arange(10)
b[b % 2 == 0] = -1
print(b)
b[[1, 3]] = [100, 200]
print(b)
b[::3] += 5
print(b)
c = np.zeros((3, 4))
c[1] = np.arange(4)
c[:, 0] = [7, 8, 9]
c[c > 6] *= 2
print(c)
np.add.at(b, [0, 0, 1], 1)
print(b)
d = np.arange(12).reshape(3, 4)
d[d > 4] = np.arange((d > 4).sum())
print(d, d[[0, 2]][:, [1, 3]], d[np.ix_([0, 2], [1, 3])])
idx = np.array([[0, 1], [1, 2]])
print(np.arange(5)[idx], d[idx])
e = np.arange(6)
s = e[1:4]
s[:] = 0
print(e, s.base is e if False else "v")
f = e.copy()
f[0] = 50
print(e[0], f[0])
g = np.where(d > 3, d, -d)
print(g, np.nonzero(g > 5), np.argwhere(g > 8), np.flatnonzero(g > 8))
print(np.take(d, [0, 2], axis=1), np.take(d, [1, 5]))
h = np.arange(6).reshape(2, 3)
np.put(h, [0, 4], [9, 8])
print(h, np.ravel_multi_index(([1, 0], [2, 1]), (2, 3)), np.unravel_index([5, 1], (2, 3)))
print(np.extract(h > 2, h), np.compress([True, False], h, axis=0))
m = np.arange(16).reshape(4, 4)
print(np.tril(m), np.triu(m, 1))
print(np.tril_indices(3))
m2 = m.copy(); np.fill_diagonal(m2, -5); print(m2, np.trace(m), m[np.diag_indices(4)])
print(np.roll(np.arange(6), 2), np.roll(m, 1, axis=1), np.flip(m, axis=0), np.rot90(m), np.fliplr(m)[0], np.flipud(m)[0])
print(np.pad(np.array([1, 2, 3]), 2), np.pad(np.array([[1, 2], [3, 4]]), ((1, 0), (0, 1)), constant_values=9))
print(np.pad(np.arange(1, 4), (2, 3), mode="edge"), np.pad(np.arange(1, 4), 2, mode="reflect"), np.pad(np.arange(1, 4), 2, mode="wrap"))
x = np.arange(5.0)
print(np.insert(x, 1, 10), np.delete(x, [0, 2]), np.append(x, [1, 2]), np.trim_zeros(np.array([0, 0, 1, 2, 0])))
for row in d:
    print(row, end=";")
print()
for v in np.arange(3):
    print(v, type(v).__name__, end=" ")
print(len(d), 5 in d, 99 in d, d.tolist(), d.item(3), d[2, 3].item())
t = tuple(d.shape)
r, c2 = d.shape
print(t, r, c2, list(d[0]), sum(d[0]), max(d[1]), sorted(d[2])[::-1])
