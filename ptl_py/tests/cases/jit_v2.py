# e1
class A:
    def name(self): return "A"
    @staticmethod
    def tag(i): return ("A", i)
class B:
    def name(self): return "B"
    @staticmethod
    def tag(i): return ("B", i)
def gen(x, n):
    for i in range(n):
        k = type(x)
        yield i
        yield k.tag(i)
def run(x, n): return [v for v in gen(x, n)]
print(run(A(), 300)[-1])
for j in range(5): print(run(B(), 3))
def one(i): return ("one", i)
def two(i): return ("two", i)
F = one
def gen2(n):
    for i in range(n):
        g = F
        yield i
        yield g(i)
print(list(gen2(300))[-1])
F = two
for j in range(5): print(list(gen2(3)))
import math
S = math.sqrt
def gen3(n):
    for i in range(n):
        g = S
        yield i
        yield g(4.0)
print(list(gen3(300))[-1])
S = math.sin
for j in range(3): print(list(gen3(3)))

# a2
class C:
    def __init__(*args):
        self = args[0]
        self.n = len(args)
        self.last = args[-1] if len(args) > 1 else None
def f(n):
    t = 0
    for i in range(n):
        c = C(i, i + 1)
        t += c.n + c.last
    return t, type(c).__name__
print(f(300))

# h1
class O: pass
class P:
    def __init__(self, v): self.v = v; self.t = [v]
def f(o, n):
    out = 0
    for r in range(n):
        o.l = [P(r), P(r + 1)]
        for i, x in enumerate(o.l):
            if i == 1:
                y = o.l
                o.l = None
        a = [r, r, r]; b = [7, 7]
        out += len(y) + y[0].v
    return out, len(y), type(y[1]).__name__
print(f(O(), 300))

# j5
class E(Exception): pass
class Z: pass
def work(a, b):
    l = [a, b]; m = {a: l}; s = "x%d" % a; t = [l, l]; u = [m, s]; v = (l, m); w = [v]; x = [w]; y = [x]
    return len(t) + len(l) + len(u) + len(y)
def init(self, x):
    for j in range(400): work(x, x + j)
def f(i, k, nm, v, o):
    a = [i, i + 1]; b = {"i": a}; c = "s%d" % i; d = (a, b, c)
    setattr(k, nm, v)
    e = E(i)
    p = o[i] + o[i]
    return [a, b, c, d, p]
def run(n):
    ks = [Z] * n; names = ["aa"] * n; vals = [init] * n; o = [1] * n
    ks[400] = E; names[400] = "__init__"; o[400] = "str"; out = []
    for i in range(n): out.append(f(i, ks[i], names[i], vals[i], o))
    return out[399:402]
print(run(500))

# e2
G = 0
class E(Exception): pass
class Z: pass
def init(self, x):
    global G
    G += 1
def f(n):
    out = []
    ks = [Z] * n; names = ["aa"] * n; vals = [init] * n
    ks[200] = E; names[200] = "__init__"
    for i in range(n):
        setattr(ks[i], names[i], vals[i])
        a = G; e = E(i); b = G
        out.append((a, b, e.args))
    return out[195:205], out[-1]
print(f(300))

# a1
class P:
    def __init__(self, v): self.v = v
    @property
    def p(self):
        if self.v % 7 == 3: raise AttributeError("no p")
        return self.v
    def __getattr__(self, n):
        return "hook " + n
def f(n):
    out = []
    for i in range(n):
        x = P(i)
        out.append(x.p)
    return out
print(f(300)[-12:])

# i3
# getattr hook: also hasattr, methods and setters; default threshold
class A:
    def __init__(self): self.d = {"k": 1}
    @property
    def x(self): return self.d["missing"] if 0 else self.nope
    def __getattr__(self, n):
        if n == "nope": raise AttributeError("nope!")
        return ("hook", n)
def f(n):
    a = A(); out = []
    for i in range(n): out.append(a.x)
    return out[-1], len(out)
print(f(300))

# a3b
class Q:
    def __init__(self, v): self.v = v
    def __eq__(self, o): return self.v == o.v
class S(Q):
    def __ne__(self, o): return "sub"
class B:
    def __ne__(self, o): return False
class N:
    def __eq__(self, o): return NotImplemented
def f(n, a, b):
    t = 0
    for i in range(n):
        if a != b: t += 1
    return t
def g(n, a, b):
    t = 0
    for i in range(n):
        r = a != b
    return r
print(f(300, Q(1), S(1)))
print(g(300, Q(1), S(1)))
def h(n, a, b):
    t = 0
    for i in range(n):
        if a != b: t += 1
    return t
print(h(300, N(), B()))

# k3
class A:
    def __ne__(self, o): return NotImplemented
    def __eq__(self, o): print("eq called"); return True
class B:
    def __ne__(self, o): return False
print(A() != 3, object() != B())

# a5
class M(type):
    def __getattribute__(c, n):
        if n == "x": return "meta"
        return super().__getattribute__(n)
class C(metaclass=M):
    x = 1
def f(n):
    t = []
    for i in range(n): t.append(C.x)
    return t[0], t[-1], len(set(t))
print(f(300))
class A:
    "doc A"
    __name__ = "zz"
class B(A): pass
def g(n):
    t = []
    for i in range(n): t.append((B.__doc__, B.__name__, B.__module__, B.__qualname__, A.__name__, B.__dict__ is None, B.__bases__ == (A,), B.__mro__[1] is A))
    return t[0], t[-1], len(set(t))
print(g(300))

# w1
# __init__ of an exception class that is no plain function, there from the start
G = 0
class I:
    def __call__(self, x):
        global G
        G += 1
        for j in range(60): t = [j, x]; u = {x: t}; v = (t, u); w = [v]
class E(Exception):
    __init__ = I()
def f(n):
    out = []
    for i in range(n):
        p = [i]; q = {"i": p}; r = "s%d" % i
        a = G; e = E(i); b = G
        out.append((a, b, p, q, r, e.args))
    return out[n-2:], sum(y - x for x, y, *_ in out)
print(f(400))

# w5_one
# other loops whose end frees the list
class O: pass
class P:
    def __init__(self, v): self.v = v
def plain(o, n):
    out = 0
    for r in range(n):
        o.l = [P(r), P(r + 1)]; i = 0
        for x in o.l:
            if i == 1:
                y = o.l; o.l = None
            i += 1
        a = [r, r, r]; b = [7, 7]
        out += len(y) + y[0].v
    return out
def one(o, n):
    out = 0
    for r in range(n):
        o.l = [P(r), P(r + 1)]
        for q in enumerate(o.l):
            if q[0] == 1:
                y = o.l; o.l = None
        a = [r, r, r]; b = [7, 7]
        out += len(y) + y[0].v
    return out
def isl(o, n):
    import itertools
    out = 0
    for r in range(n):
        o.l = [P(r), P(r + 1)]; i = 0
        for q in itertools.islice(o.l, 5):
            if i == 1:
                y = o.l; o.l = None
            i += 1
        a = [r, r, r]; b = [7, 7]
        out += len(y) + y[0].v
    return out
for f in (one,):
    try: print(f(O(), 300))
    except Exception as e: print(f.__name__, type(e), e)

# w3
# no positional parameter but keyword-only and **kw; and one with self + *args
class C:
    def __init__(*args, k=3, **kw):
        self = args[0]; self.n = len(args) + k + len(kw)
class D:
    def __init__(self, *args): self.n = args
def g(n):
    t = 0
    for i in range(n):
        d = D(i, i + 1); t += d.n[1]
    return t
print(g(300))
def f(n):
    t = 0
    for i in range(n):
        c = C(i, z=1); t += c.n
    return t, type(c).__name__
print(f(300))

