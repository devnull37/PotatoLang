# instructions that need no frame, asked for by compiled code
import sys, functools
from collections import defaultdict, OrderedDict
class P:
    n = 0
    def __init__(self, a, *, b=2): self.a = a; self.b = b
    @property
    def total(self): return self.a + self.b
    @total.setter
    def total(self, v): self.a = v - self.b
    def __getattr__(self, k):
        if k.startswith("x"): return len(k)
        raise AttributeError(k)
    def __contains__(self, k): return k < self.a
    def __getitem__(self, k):
        if k > 5: raise IndexError(k)
        return k * self.a
    def __setitem__(self, k, v): self.a += v
    def __len__(self): return self.a
    def __radd__(self, o): return ("radd", o)
    def __call__(self, *a, **k): return len(a) + len(k)
    def __str__(self): return f"P{self.a}"
    def __hash__(self): return self.a
    def __eq__(self, o): return isinstance(o, P) and self.a == o.a
    def __iter__(self): return iter([self.a, self.b])
class Q(P):
    def __init__(self, a): super().__init__(a, b=3)
    def __getattribute__(self, k):
        if k == "zz": return 9
        return super().__getattribute__(k)
def ops(n):
    p = P(3); q = Q(4); t = 0; d = {}; s = set()
    for i in range(n):
        p.total = i % 7
        t += p.total + p.xyz + q.zz + q.a
        if i % 5 in p: t += 1
        t += p[i % 5]
        p[1] = 1
        if p: t += 2
        if not q: t += 100
        d[p] = i; s.add(q)
        t += p(1, 2, k=3) + q(*[1, 2], **{"r": 1})
        x, y = p
        t += x * y
        u = i + p if i % 3 == 0 else (0, i)
        t += u[1]
        for z in q: t += z
        t += len(f"{p}{q!s:>4}")
    return t, len(d), len(s)
print(ops(400))
def handled(n):
    out = []
    def bad(x): raise KeyError(x)
    class C:
        @property
        def p(self): raise ValueError("p")
        def __add__(self, o): raise TypeError("add")
        def __lt__(self, o): raise RuntimeError("lt")
    c = C()
    for i in range(n):
        try:
            raise OSError(i)
        except OSError as e:
            for f in (lambda: list(map(bad, [i])), lambda: c.p, lambda: c + 1, lambda: sorted([c, c]), lambda: bad(i)):
                try: f()
                except Exception as g:
                    if i % 97 == 0: out.append((type(g).__name__, repr(g.__context__)))
            k = sys.exc_info()[1]
            if k is not e: out.append("lost")
        if sys.exc_info()[0] is not None: out.append("stays")
    return out
print(handled(200))
def gen_handled(n):
    def g():
        try: raise ValueError(1)
        except ValueError:
            for i in range(n): yield i
            try: list(map(int, ["x"]))
            except ValueError as e: yield repr(e.__context__)
    return list(g())[-2:]
print(gen_handled(300))
total = ""
other = None
for i in range(2000):
    total += str(i % 10)
    if i == 1000: other = total
    if i == 1500: total += total
print(len(total), len(other), total[:30], total[-30:])
def grow(n):
    s = ""; keep = []; a = ["", ""]
    for i in range(n):
        s += "ab"
        t = s
        s += "c"
        if i % 50 == 0: keep.append(t)
        a[i % 2] += s[-2:]
    return s[-9:], [len(k) for k in keep], len(a[0]), keep[-1][-6:]
print(grow(400))
class T:
    s = ""
t = T()
for i in range(1500):
    t.s += "xy"
    T.s += "é"
print(len(t.s), len(T.s), T.s[-3:])
def err(n):
    r = []
    s = "a"
    for i in range(n):
        try:
            if i % 100 == 99: s += i
            else: s += "b"
        except TypeError as e: r.append(str(e))
    return len(s), r[0], len(r)
print(err(500))
od = OrderedDict()
for i in range(600):
    od[i % 20] = i
    od.move_to_end(i % 7) if i % 7 in od else None
    if len(od) > 15: od.popitem(last=False)
print(list(od.items()))
@functools.lru_cache(maxsize=None)
def ways(n, k): return 1 if n == 0 else 0 if n < 0 or k == 0 else ways(n, k - 1) + ways(n - k, k)
print(ways(60, 30))
def wraps(f):
    @functools.wraps(f)
    def w(*a, **k): w.n += 1; return f(*a, **k)
    w.n = 0
    return w
@wraps
def add(a, b=1): return a + b
print(sum(add(i, b=i) for i in range(500)), add.n)
def deep(n):
    class R:
        def __getattr__(self, k): return getattr(self, k + "x")
    r = 0
    for i in range(n):
        try: R().q
        except RecursionError: r += 1
    return r
print(deep(40))
