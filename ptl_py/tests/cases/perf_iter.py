import itertools as it
from itertools import chain, islice, count, cycle, product, permutations, combinations, combinations_with_replacement, repeat, accumulate
print(list(chain([1, 2], (3, 4), range(3), "ab", {5: 6}, iter([7]), (x for x in [8, 9]), [], ())))
print(list(chain()), list(chain([])), list(chain.from_iterable([[1], [2, 3], []])), list(chain.from_iterable(["ab", "cd"])))
c = chain([1, 2, 3], [4, 5])
print(next(c), next(c), list(c), list(c))
l = [1, 2, 3]
c = chain(l, [9])
out = []
for x in c:
    out.append(x)
    if x == 1: l.append(100)
print(out)
print(list(islice(range(10), 3)), list(islice(range(10), 2, 5)), list(islice(range(10), 1, None, 3)), list(islice(range(10), 0, 10, 4)), list(islice("abcdef", 4, 2)), list(islice([], 5)), list(islice(count(), 5)))
src = iter(range(10))
print(list(islice(src, 3)), list(src))
src = iter(range(10))
print(list(islice(src, 2, 4)), next(src))
src = iter(range(10))
print(list(islice(src, 0)), next(src))
src = iter(range(10))
print(list(islice(src, 1, 3, 5)), next(src))
sl = islice(range(100), 5, 50, 7)
print(next(sl), next(sl), list(sl), list(sl))
for bad in ((-1,), (1, -1), (0, 1, 0), ("a",)):
    try: list(islice(range(5), *bad))
    except (ValueError, TypeError) as e: print(type(e).__name__, e)
c = count()
print(next(c), next(c), next(c))
c = count(10, -3)
print([next(c) for _ in range(4)])
c = count(2.5, 0.5)
print([next(c) for _ in range(4)])
c = count(2**62, 2**62)
print([next(c) for _ in range(4)])
c = count(-2**63, -1)
print([next(c) for _ in range(3)])
c = count(5)
print(list(islice(c, 3)), next(c), repr(c))
print(list(islice(count(1, 2), 5)), list(zip(count(), "abc")))
cy = cycle("abc")
print([next(cy) for _ in range(8)])
print(list(islice(cycle([1, 2]), 5)), list(cycle([])), list(islice(cycle(range(3)), 7)))
g = (x for x in range(3))
cy = cycle(g)
print([next(cy) for _ in range(7)])
print(list(product([1, 2], "ab")), list(product([1, 2], repeat=2)), list(product()), list(product([])), list(product([1], [])), list(product(repeat=0)), list(product("ab", repeat=0)))
pr = product(range(2), range(2))
print(next(pr), list(pr), list(pr))
print(list(product([1, 2], [3], [4, 5])))
print(list(permutations([1, 2, 3])), list(permutations("abc", 2)), list(permutations([1, 2], 0)), list(permutations([1, 2], 3)), list(permutations([])), list(permutations(range(4), 3))[:5], len(list(permutations(range(5)))))
pm = permutations(range(3))
print(next(pm), next(pm), list(pm), list(pm))
print(list(combinations("abcd", 2)), list(combinations(range(4), 0)), list(combinations(range(3), 4)), list(combinations([], 0)), list(combinations(range(5), 3))[-3:], len(list(combinations(range(10), 5))))
print(list(combinations_with_replacement("abc", 2)), list(combinations_with_replacement(range(3), 0)), list(combinations_with_replacement([], 2)), list(combinations_with_replacement([], 0)), len(list(combinations_with_replacement(range(6), 4))))
cb = combinations(range(4), 2)
print(next(cb), list(cb), list(cb))
big = list(product(range(30), range(30), range(30)))
print(len(big), big[0], big[-1], big[12345], sum(a * b + c for a, b, c in big))
print(sum(1 for _ in permutations(range(8), 4)), sum(sum(p) for p in combinations(range(20), 5)))
print(list(accumulate([1, 2, 3, 4])), list(accumulate([1, 2, 3], lambda a, b: a * b)), list(accumulate([1, 2, 3], initial=10)), list(accumulate([])))
for bad in (lambda: list(product(5)), lambda: list(permutations(5)), lambda: list(combinations([1, 2], -1)), lambda: list(permutations([1], -1)), lambda: list(chain(5)), lambda: list(cycle(5))):
    try: bad()
    except (TypeError, ValueError) as e: print(type(e).__name__, e)
t1 = list(islice(chain(range(5), count(100)), 3, 8))
print(t1, list(islice(cycle(chain([1], [2])), 5)))
print(list(zip(chain("ab", "cd"), islice(count(5), 10), cycle([0, 1]))))
print(sum(islice(count(), 1000)), sum(chain(range(1000), range(1000))), max(chain([1, 5], [3])), sorted(chain([3, 1], [2])), tuple(islice(count(10), 3)), sorted(set(islice(cycle("ab"), 10))))
# groupby and namedtuple fields
from itertools import groupby
from collections import namedtuple
print([(k, list(g)) for k, g in groupby([1, 1, 2, 2, 2, 1, 3])])
print([(k, list(g)) for k, g in groupby("aabbbcA", key=str.lower)])
print([(k, len(list(g))) for k, g in groupby(sorted("mississippi"))])
print([k for k, g in groupby([])], [k for k, g in groupby([1])], [(k, list(g)) for k, g in groupby([[1], [1], [2]])])
print([(k, list(g)) for k, g in groupby(range(10), key=lambda x: x // 3)])
gs = [(k, g) for k, g in groupby([1, 1, 2, 3, 3])]
print([(k, list(g)) for k, g in gs])
gb = groupby([1, 1, 2, 2, 3])
k1, g1 = next(gb)
print(k1, next(g1))
k2, g2 = next(gb)
print(k2, list(g1), list(g2))
gb = groupby([1, 1, 2, 2, 3])
k1, g1 = next(gb)
print(next(g1), list(g1), list(g1))
print(next(gb)[0], next(gb)[0])
try: next(gb)
except StopIteration: print("stop")
gb = groupby([1, 1, 1, 2])
k, g = next(gb)
print(k, [x for x in g][:2], next(gb)[0])
nan = float("nan")
print([(k, len(list(g))) for k, g in groupby([nan, nan, 1.0, 1, True])])
print([(k, list(g)) for k, g in groupby([1, 2, 3], key=lambda x: 0)])
def bad(x):
    if x == 3: raise KeyError(x)
    return x
try: print([(k, list(g)) for k, g in groupby([1, 2, 3, 4], key=bad)])
except KeyError as e: print("KeyError", e)
P = namedtuple("P", "x y z")
p = P(1, 2, 3)
print(p.x, p.y, p.z, p[0], p._fields, p._replace(y=9), p._asdict(), tuple(p), len(p), p == (1, 2, 3), P._make([4, 5, 6]).z)
class Q(P):
    pass
q = Q(7, 8, 9)
print(q.x, q.z, q)
class R(tuple):
    first = property(lambda self: self[0])
print(R((5, 6)).first)
E = namedtuple("E", "a")
print(E(3).a, E._make([4]).a)
for bad in (lambda: p.w, lambda: P(1, 2), lambda: P(1, 2, 3, 4)):
    try: bad()
    except (AttributeError, TypeError) as e: print(type(e).__name__, e)
# skips longer than the in-place step takes
import itertools
print(list(itertools.islice(itertools.count(), 1000, 1003)))
print(list(itertools.islice(range(1000), 100, 500, 150)))
print(list(itertools.islice(iter([1, 2, 3]), 100, None)))
it = iter(range(500))
print(list(itertools.islice(it, 200, 205)), next(it))

# map with one source and filter(None) over a list
print(list(map(int, ["1", " 2", "-3", "4_000"])), list(map(str, [1, 2.5, None, "x", (1,)])), list(map(float, "123")))
m = map(int, ["1", "x", "3"])
print(next(m))
try:
    next(m)
except ValueError as e:
    print("ValueError", e)
print(next(m), next(m, "end"))
vals = [0, 1, "", "a", None, True, False, -1, 0.0, 2.5, [], [0], {}, (), "0"]
print(list(filter(None, vals)))
print(list(filter(None, [0, 0, 0])), list(filter(None, [])), sum(filter(None, range(5))))
it = filter(None, [0, 7, 0, 8])
print(next(it), next(it), next(it, "end"), next(it, "end"))
src = [1, 0, 2]
f = filter(None, src)
print(next(f))
src.extend([0, 3])
print(list(f))
src.append(4)
print(list(f))

class B:
    def __init__(self, v): self.v = v
    def __bool__(self): print("bool", self.v); return self.v
    def __repr__(self): return f"B({self.v})"

print(list(filter(None, [1, B(False), B(True), 0, B(True)])))
