import random
r = random.Random(5)
print([1,2,3,2,2].count(2), [1,2,3].count(9), [1.0, 1, True, 1+0j].count(1), ["a","b","a"].count("a"), [None, 0, None].count(None))
print([3,4,5].index(4), (3,4,5).index(5), [1,2,3,4,5].index(4, 1, 4))
for f in (lambda: [1,2].index(7), lambda: (1,2).index(7), lambda: [1,2].index(2, 0, 1), lambda: [1,2].index("x")):
    try: f()
    except ValueError as e: print("VE", e)
l = [1,2,3,2]; l.remove(2); print(l)
try: l.remove(99)
except ValueError as e: print("VE", e)
nan = float("nan")
print([nan].count(nan), [nan, nan].index(nan))
class E:
    def __init__(s, v): s.v = v
    def __eq__(s, o): return (o.v if isinstance(o, E) else o) == s.v
    def __hash__(s): return hash(s.v)
print([E(1), 1, E(2), 2, 1].count(1), [E(1), 5, E(2)].index(2), [1, E(1)].count(E(1)))
class M:
    log = []
    def __eq__(s, o): M.log.append(1); return False
    __hash__ = None
m = M()
print([1, m, 2].count(5), len(M.log))
# mutating list in __eq__
class Mut:
    def __init__(s, l): s.l = l
    def __eq__(s, o): s.l.clear(); return False
ml = []
ml.extend([Mut(ml), 1, 2, 3])
print(ml.count(1))
big = list(range(10000)) * 2
print(big.count(77), big.index(9999), big.count(-1), (tuple(big)).count(5))
print(["x"*50]*3 == ["x"*50]*3, ["ab", "cd"].index("cd"), [b"a", b"b"].index(b"b"))
# sum
print(sum([]), sum([1,2,3]), sum([1,2,3], 10), sum([0.1]*10), sum([0.1, 0.2, 0.3]), sum([1, 2.5, 3]), sum([1.5, 2, True]))
print(sum([2**62, 2**62]), sum([2**62, 2**62, -2**62]), sum((1,2,3)), sum(range(10)), sum(range(5, 100, 7)), sum(range(10, 0, -3), 5), sum(range(0)), sum(range(3), 0.5))
print(sum([[1],[2]], []), sum([(1,),(2,)], ()), sum([1e308, 1e308, -1e308]), sum([float("inf"), 1.0]), sum([float("nan"), 1]))
print(sum([True, True, 2]), sum([1, 2**70, 3]), sum([0.1]*3, 1), sum([1, 2], 0.5), sum([2**53 + 1, 0.0]))
class N:
    def __init__(s, v): s.v = v
    def __radd__(s, o): return N(o + s.v)
    def __add__(s, o): return N(s.v + (o.v if isinstance(o, N) else o))
print(sum([N(1), N(2)]).v, sum([1, N(2), 3]).v)
for bad in ([1, "a"], ["a", "b"], [1.5, None]):
    try: sum(bad)
    except TypeError as e: print("TE", e)
try: sum(["a"], "")
except TypeError as e: print("TE", e)
print(sum(range(10**6)), sum(range(-5, 5)), sum(range(2**62, 2**62 + 3)))
print(sum(range(2**62 - 3, 2**62)), sum(range(10), -45))
# min max
print(min([3,1,2]), max([3,1,2]), min((3,1,2)), max((1.5, 2.5, -1.0)), min(["b","a","c"]), max(["b","a","c"]))
print(min(range(5)), max(range(5)), min(range(5, 0, -1)), max(range(5, 0, -1)), min(range(0, 10, 3)), max(range(0, 10, 3)))
print(min([1, 2.5, 0]), max([1, 2.5, 3]), min([True, 0]), max([False, 1, True]), max([1, 1.0]), max([1.0, 1]), min([1.0, 1]), min([1, 1.0]))
print(max([nan, 1.0]), max([1.0, nan]), min([nan, 1.0]), min([1.0, nan]), max([1.0, nan, 2.0]), min([2.0, nan, 1.0]))
print(min(1, 2), max(1, 2), min(2.5, 1.5), max(2.5, 1.5), min(1, 1.0), max(1, 1.0), min("a", "b"), max([1], [2]), min(3, 3), max(nan, 1.0), max(1.0, nan))
for bad in ([], [1, "a"], ["a", 1], (1, None)):
    try: print(max(bad))
    except (ValueError, TypeError) as e: print(type(e).__name__, e)
print(max([], default=7), min((), default=None), max([1, 2], key=lambda x: -x), min(["bb", "a"], key=len))
big = [r.randrange(-1000, 1000) for _ in range(10000)]
print(min(big), max(big), sum(big), min(map(str, big)), max(str(x) for x in big))
fl = [r.random() for _ in range(10000)]
print(min(fl), max(fl), sum(fl), sum(fl, 1.0), min(fl + [-1]), max(fl + [2]))
st = [str(r.randrange(10**9)) for _ in range(10000)]
print(min(st), max(st), min(tuple(st)), max(tuple(st)))
print(any([0, 0, 1]), any([]), all([]), all([1, 2, 0]), any([None, "", 0.0]), all([1, "a", 2.5, True]), any(["", "x"]), all(("a", "")))
print(any([[], 0]), any([[1]]), all([[1], 1]), all([[], 1]), any(x for x in [0, 1]))
class T:
    def __bool__(s): print("bool"); return True
print(any([0, T(), T()]), all([1, T(), 0, T()]))
print(any([0.0] * 5000 + [1]), all([1] * 5000 + [0]), any([0] * 10000), all([1] * 10000))
# long equal-length strings in the searches
a = "ab" * 400
b = "ab" * 399 + "ac"
xs = [a, b, "".join(["ab"] * 400), a.upper(), 1, None]
print(xs.count(a), xs.count(b), xs.index(b), xs.index(a, 1), a in xs, max([a, b, a]) == b, min([b, a, b]) == a)
ys = [a.encode(), b.encode(), a.encode()]
print(ys.count(a.encode()), ys.index(b.encode()))
xs.remove(b)
print(len(xs), xs.count(b))
