import sys, traceback
class MyErr(Exception): pass
class Rich(Exception):
    def __init__(self, a, b): super().__init__(a); self.b = b
class D:
    live = 0
    def __init__(self): D.live += 1
    def __del__(self): D.live -= 1
def deep(k, x):
    d = [k, x]
    if k == 0:
        if x % 3 == 0: raise ValueError("v%d" % x)
        if x % 3 == 1: raise MyErr(x, d)
        return x
    return deep(k - 1, x) + 1
def look(d, k): return d[k]
def div(a, b): return a // b
def neg(x):
    if x < 0: raise ValueError
    return x ** 0.5
class Acc:
    def __init__(self, n):
        if n % 5 == 0: raise ValueError("five", n)
        self.n = n
    def take(self, k):
        t = D()
        if k > self.n: raise RuntimeError("no")
        self.n -= k; return self.n
def run(n):
    s = 0; c = {}
    dd = {i: i for i in range(0, 50, 2)}
    for i in range(n):
        try: s += deep(3, i)
        except ValueError as e: s += len(e.args[0])
        except MyErr as e: s += e.args[0]; c[type(e).__name__] = c.get(type(e).__name__, 0) + 1
        try: s += look(dd, i % 50)
        except KeyError as e: s -= e.args[0]
        try: s += div(i, i % 4)
        except ZeroDivisionError as e: s ^= 1
        try: s += int(neg(i % 7 - 2))
        except ValueError as e: s += len(e.args)
    return s, c
print(run(20000))
def accs(n):
    bad = 0; tot = 0
    for i in range(n):
        try:
            a = Acc(i % 11); tot += a.take(i % 7)
        except ValueError as e: bad += e.args[1]
        except RuntimeError: bad += 1
    return bad, tot
print(accs(20000), D.live)
# the traceback through compiled frames
for i in range(20000):
    try: deep(3, i)
    except Exception as e:
        if i > 19990: print([(f.name, f.lineno) for f in traceback.extract_tb(e.__traceback__)], e, e.__context__)
# contexts
def ctx(n):
    out = []
    for i in range(n):
        try: raise KeyError(i)
        except KeyError as k:
            try: deep(2, i)
            except Exception as e:
                assert e.__context__ is k, i
                if i > n - 3: out.append(repr(e.__context__))
    return out
print(ctx(15000))
same = ValueError("one")
def again(x):
    if x % 2: raise same
    return x
def twice(n):
    s = 0
    for i in range(n):
        try: s += again(i)
        except ValueError as e: s += (e is same)
    return s
print(twice(9000))
def not_exc(x):
    if x > 8990: raise 5
    return x
def bad(n):
    k = 0
    for i in range(n):
        try: k += not_exc(i)
        except TypeError as e: k += 7; m = str(e)
    return k, m
print(bad(9000))
def rich(x):
    if x & 1: raise Rich(x, "b")
    return 0
def rr(n):
    s = 0
    for i in range(n):
        try: rich(i)
        except Rich as e: s += e.args[0] + len(e.b)
    return s
print(rr(9000))
G = 0
def glob(x):
    global G
    G += 1
    if x % 2: raise IndexError(G)
    G += 1
def gg(n):
    s = 0
    for i in range(n):
        try: glob(i)
        except IndexError as e: s += e.args[0] - G
    return s, G
print(gg(9000))
def outer(x):
    try: return deep(1, x)
    except ValueError as e: return -1
    finally: D()
print(sum(outer(i) if i % 3 != 1 else 0 for i in range(15000)), D.live)
def boom(x):
    if x == 14999: raise MyErr("end")
    return x
def top(n):
    for i in range(n): boom(i)
top(20000)
