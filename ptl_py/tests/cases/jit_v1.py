# u2
def ff(x): return ('ff', x)
keep = ff
n = 0
bad = 0
for i in range(400):
    try:
        if i % 3 == 0: raise ValueError(i)
    except ValueError as ff: n += 1
    if i % 3: ff = keep
    try: r = ff(i)
    except NameError as z: bad += 1
print(n, bad, r)

# u3
n = 0
log = []
for i in range(400):
    max = min
    try:
        if i % 3 == 0: raise ValueError(i)
    except ValueError as max: n += 1
    log.append(max(i, 7))
print(n, log[-9:])

# g3
import math, random
def a1(x): return ('a1', x)
def b1(x): return ('b1', x)
class A:
    def __init__(s, x): s.x = x
    def m(s): return 'A', s.x
class B:
    def __init__(s, x): s.x = x
    def m(s): return 'B', s.x
bm = A(5).m; bn = B(6).m
def g1(n):
    i = 0
    while i < n:
        if i == 330: h = hex
        else: h = abs
        yield i
        yield h(i)
        i += 1
def g2(n):
    i = 0
    while i < n:
        if i == 330: h = b1
        else: h = a1
        yield i
        yield h(i)
        i += 1
def g3(n):
    i = 0
    while i < n:
        if i == 330: h = B
        else: h = A
        yield i
        yield h(i).m()
        i += 1
def g4(n):
    i = 0
    while i < n:
        if i == 330: h = str
        else: h = int
        yield i
        yield h(i)
        i += 1
def g5(n):
    i = 0
    while i < n:
        if i == 330: h = random
        else: h = math
        yield i
        yield h.__name__
        i += 1
def g6(n):
    i = 0
    while i < n:
        if i == 330: h = bn
        else: h = bm
        yield i
        yield h()
        i += 1
for g in [g1, g2, g3, g4, g5, g6]:
    r = list(g(400)); print(g.__name__, r[657:665])

# v5
def side(x):
    global r
    if x % 90 == 89: r = range(7, 9)
    return x
r = range(1)
bad = []
for x in map(side, range(400)):
    for k in r:
        if k > 3: bad.append((x, k))
    r = range(2)
print(bad)

# v1
# a global range that is not an object yet, and an instruction that runs Python code only now and then
class C:
    def __init__(s, v): s.v = v
    def __lt__(s, o):
        global r
        r = range(100, 103)
        return s.v < o.v
good = [3, 1, 2]
odd = [C(2), C(1)]
L = [good] * 400
for i in (150, 251, 390): L[i] = odd
t = 0; bad = []
for i in range(400):
    r = range(i % 3)
    l = sorted(L[i])
    k = 0
    for j in r: k += j
    if k > 5: bad.append((i, k))
    t += k
print(t, bad)
r = None

# v4
# map/filter objects that run Python code while a for loop holds global scalars
def side(x):
    global cnt, lim, name
    cnt += 1
    if x == 250: lim = 'changed'; name = [x]
    return x
cnt = 0; lim = 5; name = 'n'
out = []
for x in map(side, range(300)):
    cnt += 2
    q = lim; w = name
    if x in (0, 249, 250, 251, 299): out.append((x, cnt, q, w))
print(out, cnt)
cnt = 0; lim = 5
r = range(2)
def side2(x):
    global r
    if x % 90 == 89: r = range(7, 9)
    return x
s = 0; bad = []
for x in map(side2, range(400)):
    k = sum(r)
    if k > 3: bad.append(x)
    s += k
    r = range(x % 3)
print(s, bad)

# u4
class E1(Exception): pass
def f(i): raise Undefined
c = {}
for i in range(200):
    try: f(i)
    except Exception as e: k = repr(e); c[k] = c.get(k, 0) + 1
print(c)

# r1
def f(n):
    r = range(n); s = r
    return r is s, r is not s, id(r) == id(s), [r, s][0] is [r, s][1]
c = {}
for i in range(300):
    k = f(i); c[k] = c.get(k, 0) + 1
print(c)
def f2(n):
    r = range(n); s = r; t = 0
    for x in r: t += x
    for x in s: t += x
    l = [r, s]
    return l[0] is l[1], t
for i in range(300): k = f2(3)
print(k)
c = {}
for i in range(300):
    r = range(5); s = r
    k = r is s; c[k] = c.get(k, 0) + 1
print(c)

