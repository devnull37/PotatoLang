import sys
def cnt(n):
    for i in range(n): yield i
def odd(it):
    for x in it:
        if x % 2: yield x
print(sum(odd(cnt(4000))), sum(x for x in odd(cnt(3000)) if x > 5))
def multi(xs):
    k = 0
    for x in xs:
        yield x
        k += 1
        if k % 3 == 0: yield ('t', k)
        if k % 5 == 0: yield str(k)
    yield None
    return 7
print(list(multi([1, 2.5, 'a', None] * 60))[-6:])
def fibg():
    a, b = 0, 1
    while True:
        yield a
        a, b = b, a + b
def take(n, it):
    r = []
    for x in it:
        r.append(x)
        if len(r) == n: return r
print(take(120, fibg())[-1], take(90, fibg())[-1])
def sender():
    t = 0
    while True:
        x = yield t
        if x is None: t += 1
        else: t += x
s = sender(); next(s)
o = []
for i in range(600): o.append(s.send(i) if i % 3 == 0 else next(s))
print(o[-5:])
def thrower():
    i = 0
    while True:
        try:
            i += 1
            yield i
        except ValueError as e: i += 100; yield str(e)
        finally: i += 1
t = thrower(); o = []
for i in range(500):
    o.append(next(t))
    if i % 50 == 49: o.append(t.throw(ValueError(i)))
t.close(); print(o[-7:])
def err(n):
    for i in range(n):
        if i == n - 1: print(1 // 0)
        yield 10 // (i + 1)
try: print(sum(err(700)))
except ZeroDivisionError as e: import traceback; print([(x.name, x.lineno) for x in traceback.extract_tb(e.__traceback__)])
def stop(n):
    for i in range(n):
        if i == 650: raise StopIteration(3)
        yield i
try:
    for x in stop(900): pass
except RuntimeError as e: print(repr(e), repr(e.__cause__))
class T:
    def __init__(s, v, l=None, r=None): s.v, s.l, s.r = v, l, r
    def walk(s):
        if s.l:
            for x in s.l.walk(): yield x
        yield s.v
        if s.r:
            for x in s.r.walk(): yield x
def tree(a, b):
    if a >= b: return None
    m = (a + b) // 2
    return T(m, tree(a, m), tree(m + 1, b))
print(sum(tree(0, 500).walk()), list(tree(0, 9).walk()))
def rec(n):
    if n: yield from rec(n - 1)
    yield n
print(sum(rec(60)))
def self_run():
    for i in range(500):
        if i == 400:
            try: next(g)
            except ValueError as e: yield str(e)
        yield i
g = self_run(); r = list(g); print(len(r), r[399:402])
def deep(k):
    for i in range(300):
        yield k
        for y in inner(i % 4): yield y
def inner(n):
    for j in range(n):
        if j == 2: yield 'two'
        else: yield j * 1.5
r = list(deep(9)); print(len(r), r[-8:])
def two(xs):
    it = iter(xs)
    for a in it:
        yield a
        for b in it:
            yield (a, b)
            break
print(list(two(list(range(700))))[-3:], list(two(tuple(range(701))))[-3:])
def gl():
    global G
    for i in range(600):
        G += 1; yield G
        G += 1
G = 0; q = 0
for v in gl():
    G += 1; q += v
print(G, q)
def fin(log):
    try:
        for i in range(400): yield [i]
    finally: log.append('fin')
log = []
for x in fin(log):
    if x[0] == 350: break
del x; print(log)
print(max(cnt(500)), sorted(odd(cnt(20))), dict(zip(cnt(3), odd(cnt(9)))), any(x > 998 for x in cnt(1000)), ','.join(str(x) for x in cnt(5)))
def rng(n):
    r = range(n); i = iter(r); L = [1, 2, 3]
    for a in i:
        yield a
        for z in L: yield z
        for z in r[:2]: yield z
print(sum(rng(300)))
def recl(n):
    for x in cnt(3):
        yield x
        if n: 
            for y in recl(n - 1): yield y
print(sum(recl(5)))
def inf(n):
    for x in cnt(2): yield from inf(n + 1)
    yield n
try: list(inf(0))
except RecursionError as e: print('rec', e)
def inf2(n):
    for i in range(1):
        for y in inf2(n + 1): yield y
try: list(inf2(0))
except RecursionError as e: print('rec', e)
