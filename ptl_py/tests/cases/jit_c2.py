import functools, traceback
def count(f):
    @functools.wraps(f)
    def w(*a, **k): w.n += 1; return f(*a, **k)
    w.n = 0; return w
@count
def add(a, b=1, *rest, scale=1): return (a + b + sum(rest)) * scale
s = 0
for i in range(6000): s += add(i, 2) + add(i, b=3, scale=2) + add(i, 1, 2, 3)
print(s, add.n)
def deco(n):
    def d(f):
        def w(*args, **kw):
            try: return f(*args, **kw)
            except ValueError as e: return n
            finally: log.append(1)
        return w
    return d
log = []
@deco(7)
def f(x, y=2):
    if x % 50 == 3: raise ValueError(x)
    return x + y
print(sum(f(i) for i in range(5000)), len(log), sum(f(i, y=3) for i in range(5000)))
def tail(a, *b, c=0, **d):
    if a == 0: return c, len(b), sorted(d)
    return tail(a - 1, *b, c=c + 1, **d)
print(tail(50, 1, 2, z=1), [tail(i % 5, i, k=i) for i in range(3000)][-1])
def g(*a):
    for x in a: yield x
print(sum(sum(g(*range(5))) for i in range(3000)))
def loc(*a): b = 3; return sorted(locals(*[]))
print([loc(i) for i in range(3000)][-1])
def err(*a, **k): raise KeyError(len(a))
def loop():
    for i in range(3000):
        try: err(*[i] * (i % 3), **{'q': i})
        except KeyError as e: r = e
    return r, len(traceback.extract_tb(r.__traceback__))
print(loop())
def bad(n):
    r = []
    for i in range(n):
        for a, k in (((1, 2, 3), {}), ((), {}), ((1,), {'x': 2})):
            try: f2(*a, **k)
            except TypeError as e: r.append(str(e))
    return set(r)
def f2(x, y): return x
print(sorted(bad(2000)))
class C:
    def __init__(self, *a): self.a = a
    def m(self, *a, k=1): return len(a) + k
    @functools.lru_cache(None)
    def c(self, *a): return sum(a)
def objs(n):
    t = 0; args = [1, 2]
    for i in range(n):
        o = C(*args, i); t += o.m(*args) + o.m(*o.a, k=2) + max(*args, i) + len([*args, *o.a])
        t += functools.partial(add, i)(*args)
    return t
print(objs(3000))
def rec(n, *a): return n if n == 0 else rec(*(n - 1, *a)) + 1
print(rec(200, 1))
try: rec(5000)
except RecursionError as e: print('deep')
