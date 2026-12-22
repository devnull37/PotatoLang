# the sort asks `<` in the same order as CPython (timsort): the log of the
# comparisons must be the same, for any order, any data and after an error
import random
seed = 7
r = random.Random(seed)
LOG = []
class V:
    __slots__ = ('k', 'i')
    def __init__(self, k, i): self.k, self.i = k, i
    def __lt__(self, o):
        LOG.append((self.i, o.i))
        return self.k < o.k
def data(n, kind):
    if kind == 0: return [r.randrange(n + 1) for _ in range(n)]
    if kind == 1: return [r.randrange(3) for _ in range(n)]
    if kind == 2: return sorted(r.randrange(n + 1) for _ in range(n))
    if kind == 3: return sorted((r.randrange(n // 3 + 1) for _ in range(n)), reverse=True)
    if kind == 4:
        out = []
        while len(out) < n:
            run = sorted(r.randrange(1000) for _ in range(r.choice([1, 2, 5, 30, 100, 300])))
            if r.random() < .5: run.reverse()
            out += run
        return out[:n]
    if kind == 5:
        a = list(range(n))
        for _ in range(r.randrange(1, 6)):
            if n: a[r.randrange(n)] = r.randrange(n + 1)
        return a
    if kind == 6:
        # long runs that interleave in blocks, for galloping
        a, step = [], r.choice([8, 20, 64])
        h = n // 2
        a += [(i // step) * 2 for i in range(h)]
        a += [(i // step) * 2 + 1 for i in range(n - h)]
        return a
    if kind == 7: return [(i % r.choice([37, 64, 101])) for i in range(n)]
    if kind == 8: return [r.randrange(n + 1) if r.random() < .1 else i for i in range(n)]
    return list(range(n, 0, -1))
def digest(log):
    h = 0
    for a, b in log: h = (h * 1000003 ^ (a * 65537 + b)) & 0xffffffffffff
    return h
SIZES = [0, 1, 2, 3, 5, 7, 10, 31, 63, 64, 65, 66, 100, 127, 128, 129, 200, 255, 500, 1000, 2111, 4096, 3000]
for trial in range(70):
    n = r.choice(SIZES) if r.random() < .8 else r.randrange(3000)
    kind = r.randrange(10)
    ks = data(n, kind)
    xs = [V(k, i) for i, k in enumerate(ks)]
    rev = r.random() < .4
    LOG.clear()
    if r.random() < .5:
        ys = sorted(xs, reverse=rev)
    else:
        ys = list(xs); ys.sort(reverse=rev)
    print(trial, n, kind, rev, len(LOG), digest(LOG), digest([(y.i, y.k) for y in ys]))

# an inconsistent order and errors give what CPython gives
for trial in range(20):
    n = r.choice([2, 5, 20, 70, 200])
    xs = [r.choice([float(r.randrange(20)), float('nan')]) if trial % 2 else float(r.randrange(20)) if r.random() > .2 else float('nan') for _ in range(n)]
    rev = r.random() < .5
    print(sorted(xs, reverse=rev)[:40])
class Chaos:
    def __init__(self, i, s): self.i, self.s = i, s
    def __lt__(self, o):
        return self.s.random() < .5
for trial in range(30):
    n = r.choice([3, 10, 64, 150, 700])
    s = random.Random(trial * 31 + seed)
    xs = [Chaos(i, s) for i in range(n)]
    xs.sort(reverse=trial % 3 == 0)
    print(trial, n, digest([(x.i, 0) for x in xs]))
class Fail:
    left = 0
    def __init__(self, k, i): self.k, self.i = k, i
    def __lt__(self, o):
        Fail.left -= 1
        if Fail.left < 0: raise ValueError("stop")
        return self.k < o.k
for trial in range(60):
    n = r.choice([2, 8, 40, 64, 100, 300])
    ks = data(n, r.randrange(10))
    xs = [Fail(k, i) for i, k in enumerate(ks)]
    Fail.left = r.randrange(1, n * 6)
    try:
        xs.sort(reverse=r.random() < .4)
        msg = 'ok'
    except ValueError as e:
        msg = str(e)
    print(trial, n, msg, len(xs), digest([(x.i, 0) for x in xs]))
for trial in range(40):
    n = r.choice([2, 5, 12, 70, 300])
    pool = [1, 2.5, 'a', 'b', (1, 2), None, True, float('nan'), b'x', [1], 10**30]
    xs = [r.choice(pool[:r.randrange(2, len(pool))]) for _ in range(n)]
    try:
        xs.sort(reverse=r.random() < .4)
        print(trial, 'ok', xs[:30])
    except TypeError as e:
        print(trial, e, xs[:30])

# plain ints: sorted, nearly sorted, reversed, with a few values
for n in (0, 1, 10, 1000, 5000):
    for a in (list(range(n)), list(range(n, 0, -1)), [r.randrange(8) for _ in range(n)], [r.randrange(10**12) - 5 * 10**11 for _ in range(n)]):
        if n > 9:
            a[3], a[n * 9 // 10] = a[n * 9 // 10], a[3]
        up, down = sorted(a), sorted(a, reverse=True)
        print(n, digest([(x, 0) for x in up]), down == up[::-1], up[:4], down[:4])
