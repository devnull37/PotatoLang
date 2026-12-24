import sys
class Shape:
    n = 0
    def __init__(self, name, *tags, **opts):
        self.name = name; self.tags = tags; self.opts = opts
    def area(self): return 0
    def scale(self, k): return self.area() * k
    def tell(self): return 'S' + self.name
class Sq(Shape):
    def __init__(self, a, *tags, **opts):
        super().__init__('sq', *tags, **opts); self.a = a
    def area(self): return self.a * self.a
    def tell(self): return 'Q' + super().tell()
class Ci(Shape):
    def __init__(self, r):
        super().__init__('ci', 1, 2, k=r); self.r = r
    def area(self): return 3 * self.r * self.r
    def tell(self):
        s = super()
        return 'C' + s.tell() + str(s.area())
class Tr(Shape):
    def __init__(self, b, h):
        super().__init__('tr', b); self.b = b; self.h = h
    def area(self): return self.b * self.h // 2
class Plain:
    def __init__(self): super().__init__(); self.x = 1
class Kid(Plain):
    def __init__(self, y): super().__init__(); self.y = y
def poly(shapes, n):
    t = 0
    for i in range(n):
        for s in shapes:
            t += s.area() + s.scale(2)
            s.n = t & 7
            t += s.n
            t += len(s.tell())
    return t
shapes = [Sq(2), Ci(3), Tr(4, 5), Shape('z')]
print(poly(shapes, 4000))
print(sum(len(Ci(i).tell()) + Ci(i).opts['k'] + len(Ci(i).tags) for i in range(5000)))
def mk(n):
    t = 0
    for i in range(n):
        q = Sq(i, 1, i, c=3); t += q.a + len(q.tags) + q.opts['c'] + q.tags[1]
        t += Kid(i).y + Kid(i).x + Plain().x
    return t
print(mk(5000))
# varargs
def va(*a): return len(a)
def vs(*a):
    t = 0
    for x in a: t += x
    return t
def kw(a, b=2, *r, k=5, **o): return a + b + len(r) + k + len(o) + o.get('z', 0)
def ko(**o):
    t = 0
    for k, v in o.items(): t += v + len(k)
    return t
def lots(n):
    t = 0
    for i in range(n):
        t += va() + va(i) + va(i, 'a', None) + vs(i, 1, 2) + vs()
        t += kw(i) if False else kw(i, 1, k=2)
        t += kw(i, 1, 2, 3, k=i, z=i, y='s')
        t += ko(a=i, bb=2) + ko()
    return t
print(lots(6000))
def log(f, *a, **k): return f(*a, **k)
print(sum(log(kw, i, 3, k=1, q=2) for i in range(4000)))
# mixed arguments
def show(x, y):
    if x is None: return y
    if isinstance(x, str): return len(x) + y
    if isinstance(x, list): return len(x)
    return x * 2 + y
def mixed(n):
    xs = [1, 'abc', None, 2.5, [1, 2], True, 10 ** 20]
    t = 0
    for i in range(n):
        for x in xs: t += show(x, i)
    return t
print(mixed(3000))
class Acc:
    def __init__(self): self._v = 0; self.log = []
    @property
    def v(self): return self._v
    @v.setter
    def v(self, x):
        if x < 0: raise ValueError('neg')
        self._v = x
        return 'ignored'
def sets(n):
    a = Acc()
    for i in range(n): a.v = i; a.v += 1
    a.v = 3.5; a.v = True
    try: a.v = -1
    except ValueError as e: print(e)
    return a.v, a._v
print(sets(9000))
class Ctx:
    def __init__(self, log): self.log = log; self.d = 0
    def __enter__(self): self.d += 1; return self
    def __exit__(self, *e): self.d -= 1; self.log.append(e[0] is None); return e[0] is KeyError
class Ctx3:
    c = 0
    def __enter__(self): Ctx3.c += 1; return Ctx3.c
    def __exit__(self, t, v, tb): self.t = t
def withs(n):
    log = []; c = Ctx(log); k = Ctx3(); t = 0
    for i in range(n):
        with c as q: t += q.d
        with k as z, c: t += z & 3
        with c:
            if i % 100 == 0: raise KeyError(i)
        with k:
            if i & 1: continue
            t += 1
    return t, len(log), sum(log), c.d, k.t
print(withs(9000))
def early(n):
    c = Ctx([])
    for i in range(n):
        with c:
            if i > n - 5: return i, c.d
print(early(8000))
