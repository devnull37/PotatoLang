import functools, traceback
from dataclasses import dataclass
@dataclass(order=True, frozen=True)
class P: x: int; y: int
class Q:
    def __init__(self, v): self.v = v
    def __lt__(self, o): return self.v < o.v
    def __eq__(self, o): return isinstance(o, Q) and self.v == o.v
    def __hash__(self): return hash(self.v) & 1023
    def __repr__(self): return f"Q{self.v}"
    def key(self): return -self.v
    def __call__(self, x): return x + self.v
def runs(n):
    ps = sorted(P(i * 7919 % 1000, i % 10) for i in range(n))
    qs = [Q(i * 31 % 977) for i in range(n)]
    s = set(qs); d = {}
    for q in qs: d[q] = d.get(q, 0) + 1
    qs.sort(); a = qs[:3]; qs.sort(key=Q.key); b = qs[:3]
    qs.sort(key=lambda q: (q.v % 10, q.v)); c = qs[:3]
    return ps[0], ps[-1], len(set(ps)), len(s), len(d), a, b, c
print(runs(3000))
k = 3
print(sum(map(lambda x: x * k, range(9000))), len(list(filter(lambda x: x % 3, range(9000)))), functools.reduce(lambda a, b: (a * 31 + b) % 1000003, range(9000)))
print(sum(map(Q(5), range(5000))), sorted(range(3000), key=lambda x: (x * 7919) % 3001)[:5])
def rec(n): return 0 if n == 0 else 1 + max(map(rec, [n - 1]))
print(rec(30), [rec(i % 7) for i in range(1000)][-1])
def bad(x):
    if x == 7000: raise ValueError(x)
    return x * 2
try: print(sum(map(bad, range(9000))))
except ValueError as e: print(e, len(traceback.extract_tb(e.__traceback__)))
def outer(x):
    try: return bad(x)
    except ValueError: return -1
print(sum(map(outer, range(9000))))
def mixed(x): return x + x
print([list(map(mixed, [i, float(i), str(i), (i,)]))[2] for i in range(2000)][-1], list(map(mixed, [2 ** 62, 1, 2 ** 63])))
def leave(x): return [y for y in locals()] if x == 6000 else x
print([v for v in map(leave, range(8000)) if isinstance(v, list)])
def cmp(a, b): return (a > b) - (a < b)
print(sorted([5, 3, 9] * 1000, key=functools.cmp_to_key(cmp))[::900])
def g(x): yield x; yield x + 1
print(sum(sum(v) for v in map(g, range(3000))))
def ctx(x):
    if x == 5000: raise KeyError(x)
    return x
def chain():
    try: [].pop()
    except IndexError:
        try: list(map(ctx, range(6000)))
        except KeyError as e: return repr(e.__context__), repr(e)
print(chain())
def deep(x): return deep(x)
try: list(map(deep, [1]))
except RecursionError as e: print('deep', e)
class Bad:
    def __init__(self, n): self.n = n
    def __lt__(self, o):
        if self.n == 500: raise TypeError('no order')
        return self.n < o.n
xs = [Bad(i * 7 % 1000) for i in range(1000)]
try: xs.sort()
except TypeError as e: print(e)
class Bs:
    def __init__(self, n): self.n = n
    def __bool__(self): return self.n % 3 == 0
    def __len__(self): return 5
print(sum(1 for i in range(6000) if Bs(i)), sum(map(len, [Bs(1)] * 5000)), any(map(Bs, [1, 2])), all(map(Bs, [3, 6])))
