import numpy as np, pickle, copy
for D in (np.int8, np.uint8, np.int16, np.uint16, np.int32, np.uint32, np.int64, np.uint64, bool):
    g = np.random.default_rng(5)
    hi = 2 if D is bool else 100
    print(np.dtype(D), g.integers(0, hi, 9, dtype=D).tolist(), g.integers(0, hi, dtype=D), type(g.integers(0, hi, dtype=D)).__name__, g.random())
    r = np.random.RandomState(5)
    print(r.randint(0, hi, 9, dtype=D).tolist(), r.randint(0, hi, dtype=D), r.random_sample())
g = np.random.default_rng(1)
print(g.integers(-128, 128, 7, dtype=np.int8), g.integers(0, 65536, 5, dtype="uint16"), g.integers(0, 255, 6, dtype=np.uint8, endpoint=True), g.integers(3, 4, 3, dtype=np.uint8))
print(g.random(5, dtype=np.float32), g.random(dtype=np.float32), g.random((2, 2)), g.random(out=np.zeros(3)))
for f in (lambda: g.integers(0, 257, 3, dtype=np.uint8), lambda: g.integers(-1, 5, 3, dtype=np.uint8), lambda: g.integers(0, 5, 3, dtype=float), lambda: np.random.randint(0, 300, 2, dtype=np.int8), lambda: g.integers(5, 5), lambda: g.random(3, dtype=int)):
    try: print(f())
    except Exception as e: print(type(e).__name__, e)
a = np.arange(6.).reshape(2, 3)
o = np.array([[1], {"a": a}, None], dtype=object)
b, p, c, d = pickle.loads(pickle.dumps([a, o, a, np.float32(1.5)]))
print(b, b is c, p[0], p[2]); print(p[1]["a"]); print(b is c, p[1]["a"] is b, d, type(d).__name__, b.dtype)
s = np.array(["ab", "c"]); t = np.array([True, False]); z = np.array([1+2j])
for x in (s, t, z, np.zeros((0, 3)), np.int8(3), np.array(5), np.array([np.nan, np.inf]), np.bool_(True), np.str_("q")):
    y = pickle.loads(pickle.dumps(x)); print(repr(y), type(y).__name__, y.dtype, copy.deepcopy(x))
class K:
    pass
k = K(); k.w = np.ones(3, np.int16); q = pickle.loads(pickle.dumps(k)); print(q.w, q.w.dtype)
