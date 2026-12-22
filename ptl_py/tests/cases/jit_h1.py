from collections import deque, defaultdict
import random, re
from random import random as rnd, randint, choice
def flips(n):
    p = list(range(n)); c = [0]*n; best = 0; r = n
    q = p[:]
    for step in range(400):
        q[:] = p[1:] + p[:1]
        p[:3] = q[2::-1]
        k = p[0]; f = 0
        while k and f < 40:
            p[:k+1] = p[k::-1]; f += 1; k = p[0]
        best = max(best, f)
        q[1:2] = (7, 8)
        q[-1:] = []
        if step % 50 == 0: q[::2] = [0]*len(q[::2])
    return best, p, q
print(flips(9))
def text(s):
    out = []
    for i in range(300):
        a = s[i % 7:]; b = s[:-1]; c = s[1:5:2]; d = s[::-1]
        out.append(a[:2] + b[-1:] + c + d[0:1])
    return ''.join(out)[:200], (1,2,3)[1:], b'abcdef'[2:4]
print(text("hello world")); print(text("héllo wörld"))
def bfs(adj, s):
    seen = {s: 0}; q = deque([s]); order = []
    while q:
        u = q.popleft(); order.append(u)
        for v, w in adj[u]:
            if v not in seen:
                seen[v] = seen[u] + w; q.append(v)
    return seen, order
adj = {i: [((i*3+k) % 200, k) for k in range(4)] for i in range(200)}
print(bfs(adj, 0))
def mixed(ps):
    t = []
    for _ in range(60):
        for a, b in ps:
            t.append((b, a))
    return t[:7], len(t)
print(mixed([(1, 'a'), (2.5, None), ('x', [1]), ((1, 2), {3})]))
try: print(mixed([(1, 2), (1, 2, 3)]))
except ValueError as e: print(e)
print(mixed([[1, 2], (3, 4), "ab"]))
def pairs():
    s = 0
    ps = [(i, i * 0.5) for i in range(500)]
    for a, b in ps: s += a * b
    for a, b in tuple(ps): s -= a
    ps2 = [(str(i), [i]) for i in range(500)]
    for a, b in ps2: s += len(a) + b[0]
    for a, a in ps2: s += len(a)
    return s
print(pairs())
def dq():
    q = deque(maxlen=5); r = deque(); t = 0
    for i in range(500):
        q.append(i); r.appendleft([i]); r.append(str(i))
        if len(r) > 10: t += len(r.pop()); t += r.popleft()[0]
        if q: t += q[0]
    while r: r.pop()
    try:
        while True: r.pop()
    except IndexError as e: print(e)
    return list(q), t, len(r)
print(dq())
random.seed(5)
def mc(n):
    h = 0
    for _ in range(n):
        x = random.random(); y = rnd()
        if x*x + y*y < 1: h += 1
    a = [randint(1, 6) for _ in range(300)]; b = [random.randint(1, 100) for _ in range(300)]; c = [choice("abc") for _ in range(300)]
    return h, sum(a), sum(b), ''.join(c)[:20], random.getrandbits(8)
print(mc(3000))
def rx():
    p = re.compile(r'(\w)(\d+)'); n = 0
    for i in range(400):
        m = p.match('a%d' % i)
        if m: n += int(m.group(2)) + m.end()
        n += len(p.findall('a1 b2 c33'))
        w = p.sub('x', 'a1-b2'); n += len(w)
    return n
print(rx())
def sl():
    s = slice(1, 3); r = []
    for i in range(300):
        x = [1, 2, 3, 4]; r = x[s]; x[s] = [9]; x[0:0] = x
        y = x[None:i % 3]; z = x[:: -1]
        try: x[::2] = [1]
        except ValueError as e: m = str(e)
    return r, x, y, z, m
print(sl())
def tr():
    n = 0
    for i in range(300):
        d = {} if i % 2 else {1: 2}; s = set() if i % 3 else {1}
        if d: n += 1
        if not s: n += 2
        while d: d.popitem()
    return n
print(tr())
class R(random.Random):
    pass
rr = R(3); f = rr.random; print([f() for _ in range(3)], sum(f() < .5 for _ in range(500)))
def swap():
    o = random.random; t = 0
    for i in range(600):
        if i == 400: random.random = lambda: 2.0
        t += random.random() > 1
    random.random = o
    return t
print(swap())
def cp():
    a = [[0, 1], [2, 3]]; 
    for i in range(500):
        b = [r[:] for r in a]; b[0][0] = i; c = a[:]
    return a, b, c is a
print(cp())
