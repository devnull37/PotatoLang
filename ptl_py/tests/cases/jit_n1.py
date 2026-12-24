import sys
def va(*a, **k): return len(a) + len(k)
class S:
    def __init__(self, a): self.a = a
class T(S):
    def __init__(self, a, *r): super().__init__(a); self.r = r
class U:
    def __init__(self, a, *r): return a
    @property
    def p(self, *q): return 3
class D:
    n = 0
    def __init__(self, *a): D.n += 1
    def __del__(self): D.n -= 1; log.append(D.n)
log = []
def drops(*a): d = D(); return 1
def loop(n):
    s = 0
    for i in range(n):
        s += va(i, 2, k=i); t = T(i, 1, 2); s += t.a + len(t.r)
        if i % 100 == 0: s += drops(i); s += len(log)
    return s
print(loop(20000), D.n, len(log), log[-3:])
def thrower(*a):
    if a[0] % 10 == 0: raise ValueError(a[0])
    return a[0]
def catch(n):
    s = 0
    for i in range(n):
        try: s += thrower(i)
        except ValueError as e: s -= e.args[0]
    return s
print(catch(20000))
def ctx(n):
    k = 0
    for i in range(n):
        try: raise KeyError(i)
        except KeyError as e:
            try: thrower(i)
            except ValueError as f: assert f.__context__ is e; k += 1
    return k
print(ctx(12000))
def info(*a): return sys.exc_info()[1]
def ei(n):
    k = 0
    for i in range(n):
        k += info(1) is None
        try: raise KeyError(i)
        except KeyError as e: k += info(1) is e
    return k
print(ei(9000))
def deep(n, *a): return 0 if n == 0 else 1 + deep(n - 1, *a)
def rec(n):
    s = 0
    for i in range(n): s += deep(i % 60, 1)
    return s
print(rec(3000))
def forever(*a): return forever(*a) + 1
def lim(n):
    k = 0
    for i in range(n):
        try: forever(i)
        except RecursionError as e: k += 1; m = str(e)
    return k, m
print(lim(40))
def mutual(n): return 0 if n <= 0 else mut2(n - 1, n)
def mut2(*a): return mutual(a[0]) + 1
print([mutual(k % 300) for k in range(3000)][-3:])
sys.setrecursionlimit(6000)
def tall(n): return mutual(n)
for i in range(300): r = tall(3000)
print(r)
def b(n):
    for i in range(n):
        try: U(1 if i > 8990 else None)
        except TypeError as e: print(i, e)
b(9000)
class Big:
    def __getattr__(self, n): return n
    def __len__(self): return 4
    def __contains__(self, k): return k % 2 == 0
    def __getitem__(self, k): return k * 2
    def __setitem__(self, k, v): self.last = v
    def __call__(self, *a): return a
def dun(n):
    b = Big(); s = 0
    for i in range(n):
        s += len(b.zork) + len(b) + (i in b) + b[i] + len(b(i, i)); b[i] = s
    return s, b.last
print(dun(12000))
G = 5
def setg(*a):
    global G
    G += 1; return G
def useg(n):
    s = 0
    for i in range(n): s += G; s += setg(i); s -= G
    return s
print(useg(12000), G)
for i in range(12000): G = setg(i); x = G
print(x)
def die(n):
    for i in range(n): thrower(i + 1 if i < 15000 else 10)
die(20000)
