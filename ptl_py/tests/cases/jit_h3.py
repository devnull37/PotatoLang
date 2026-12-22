import sys
class D:
    def __init__(s, n): s.n = n
    def __del__(s): log.append(s.n)
log = []
def f(k):
    for i in range(k):
        for x in [D(1), D(2)]: pass
        log.append('end')
        for x in (D(3),): pass
        x = None
        log.append('-')
    return len(log)
print(f(300), log[:14], log[-9:])
def grow():
    t = 0
    for i in range(300):
        a = [1, 2, 3]
        for x in a:
            if len(a) < 8: a.append(x + 1)
            t += x
        for x in a:
            if x == 3: a.remove(x)
            t += x
        for x in a[:]:
            a.clear(); t += x
    return t
print(grow())
def brk(rows):
    n = 0
    for r in rows:
        for x in r:
            if x > 3: break
            n += x
        else: n += 1000
        for y, z in [(1, 2), (3, 4)]:
            if y == 3: continue
            n += z
        for x in r:
            try:
                if x == 2: raise ValueError(x)
                n += 1
            except ValueError as e: n += e.args[0]
    return n
print(brk([[i % 5, i % 7, i % 3] for i in range(600)]))
def mix(xs):
    n = 0
    for s in xs:
        for c in s: n += 1 if c == 'a' else 2
    return n
print(mix([['a', 'b'], ('a',), 'aab', {'a': 1}] * 200))
def poly(xs):
    r = []
    for _ in range(200):
        for x in xs: r.append(x)
    return r[-5:], len(r)
print(poly([1, 2.0, 'x', None, (1,)]))
def ret(xs, k):
    for i, x in enumerate(xs):
        for y in xs:
            if y == k: return i, y
    return None
print([ret([1, 2, 3], j % 5) for j in range(500)][-6:])
def nested(n):
    m = [[(i, j) for j in range(4)] for i in range(n)]; t = 0
    for row in m:
        for a, b in row:
            for c, d in row: t += a * d - b * c + 1
    return t
print(nested(60))
def bad(rows):
    t = 0
    for i in range(300):
        for a, b in rows: t += a
    return t
print(bad([[1, 2], (3, 4)]), bad([(1, 2), [3, 4]]))
def exc(rows):
    out = []
    for i in range(200):
        try:
            for a, b in rows: out.append(a)
        except (ValueError, TypeError) as e: out.append(str(e))
    return out[-4:], len(out)
print(exc([(1, 2), (1, 2, 3)]), exc([(1, 2), 5]), exc([(1, 2), (1,)]))
def gen(xs):
    for x in xs:
        for y in xs: yield x * y
print(sum(sum(gen([1, 2, 3])) for _ in range(300)))
def sl(a, s, b):
    r = []
    for i in range(250):
        r.append(a[i % 4:i % 9]); r.append(s[i % 3:]); r.append(b[:i % 4]); r.append(a[::-1][0]); x = a[-3:-1:1]
        k = i % 4; w = a[k:]; k = w[:1]; w[:] = k; w[1:1] = (5, 6); w[::2] = [0, 0]
        try: a[::0]
        except ValueError as e: r.append(str(e))
        try: w[::2] = [1]
        except ValueError as e: r.append(str(e))
        try: a['x':]
        except TypeError as e: r.append(str(e))
        c = list(a); c[1:3] = c; c[2:1] = [9]; r.append(c); c = c[1:]; 
        q = [1, 2, 3]; q[0:2] = q[1:3]; r.append(q)
    return r[-14:], w, k, c
print(sl([1, 2, 3, 4, 5, 6], 'héllo', b'abc')); print(sl([[1], 2, 3, 4, 5, 6], 'hello', (1, 2)))
class S:
    def __getitem__(s, i): return i
    def __setitem__(s, i, v): s.v = (i, v)
def us(o):
    for i in range(300): r = o[1:i]; o[:i:2] = i
    return r, o.v
print(us(S()))
