import numpy as np
def t(f):
    try: r = f(); print(repr(r))
    except Exception as e: print(type(e).__name__, str(e)[:60])
a = np.arange(6); v = a[1:]
a.flags.writeable = False
t(lambda: a.__setitem__(0, 9)); print(a.flags.writeable, a.flags["WRITEABLE"], v.flags.writeable)
v[0] = 7; print(a, a[2:].flags.writeable)
a.flags.writeable = True; a[0] = 5; print(a)
a.setflags(write=False); t(lambda: a.fill(1)); a.setflags(write=True); a.fill(1); print(a)
b = np.frombuffer(b"\x01\x00\x02\x00", dtype=np.int16); t(lambda: b.__setitem__(0, 1)); t(lambda: b.setflags(write=True))
c = np.frombuffer(bytearray(4), dtype=np.int16); c[0] = 3; print(c, b.copy().flags.writeable)
m = np.zeros((4, 4))
for x, y in ((m[::2], m[1::2]), (m[:2], m[2:]), (m[:, 0], m[:, 1]), (m, m.T), (m[:2], m[1:3]), (m, m.copy()), (m[0:0], m)):
    print(np.shares_memory(x, y), np.may_share_memory(x, y))
t(lambda: bool(np.array([]))); t(lambda: np.sum(i for i in range(3))); t(lambda: np.nansum([])); t(lambda: np.nansum([np.nan])); t(lambda: np.sum([]))
q = np.zeros(4); np.put(q, [0, 2], [1, 2]); print(q); z = np.zeros((2, 3)).T; np.put(z, [1, 4], 5); print(z)
import io
f = io.BytesIO(); np.save(f, np.arange(3)); f.seek(0); r = np.load(f); r[0] = 8; print(r)
print(all([hasattr(m, n) for n in ("__len__", "__iter__", "__array__", "__getitem__", "__add__", "__float__")]), a.__len__(), a.__add__(1), a.__radd__(1), a.__array__() is a)
f = np.zeros(3); w = f[1:]; f.reshape(3, 1)[2] = 4; w[0] = 2; print(f, w)
f = np.arange(6.).reshape(2, 3); f.T[2] = 0; f.ravel()[0] = 9; f[:, 1] += 5; print(f)
