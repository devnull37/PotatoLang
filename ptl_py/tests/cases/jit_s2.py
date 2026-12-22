# identity, types, tuple keys, notes
import gc
class A:
    def __init__(self, n): self.n = n; self.l = [n]; self.d = {}; self.me = None; self.e = 5; self.f = 6; self.g = [1]
class B(A):
    def name(self): return type(self).__name__ + self.__class__.__name__
def ids(n):
    a = A(1); b = B(2); r = [0] * 12; x = [a, b, None, 1, 2.5, True, "q", [], (), len, 10**30, A]
    for i in range(n):
        y = x[i % 12]; z = x[(i * 7) % 12]
        if y is z: r[0] += 1
        if y is not z: r[1] += 1
        if y is None: r[2] += 1
        if y is a: r[3] += 1
        if y is not True: r[4] += 1
        if y is 1: r[5] += 1
        if type(y) is int: r[6] += 1
        if type(y) is type(z): r[7] += 1
        if type(b) is B and b.__class__ is not A: r[8] += 1
        if y is len: r[9] += 1
        if y is A: r[10] += 1
        r[11] += len(b.name())
    return r
import warnings; warnings.simplefilter("ignore")
print(ids(2400))
def keys(n):
    d = {}; s = set(); t = 0
    for i in range(n):
        k = (i % 7, i % 5)
        d[k] = d.get(k, 0) + i
        d[(k, "a", 1.5)] = i
        s.add(k); s.add((i % 3, None)); s.add((k, k))
        if k in d and (k, k) in s: t += 1
        try: d[([], 1)] = 1
        except TypeError as e: t += len(str(e))
    return len(d), len(s), t, d[(1, 1)], sorted(k for k in s if len(k) == 2 and type(k[0]) is int and k[1] is not None)[:3]
print(keys(700))
def cycles(n):
    out = 0
    for i in range(n):
        a = A(i); b = A(i)
        a.me = b; b.me = a; a.l.append(b); a.d["x"] = a; a.g[0] = a
        a.new = [a]; b.other = (a,)
        out += a.me.me.n + len(a.new) + b.other[0].n
    return out
print(cycles(500)); gc.collect()
def nested(n):
    c = [None]
    def put(x): nonlocal c; c = x; return c
    for i in range(n): put([c] if i % 50 else [i])
    k = 0
    while isinstance(c[0], list): c = c[0]; k += 1
    return k, c
print(nested(777))
