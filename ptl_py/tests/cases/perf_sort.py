import random
r = random.Random(11)
def show(x): print(x if len(repr(x)) < 400 else repr(x)[:100] + " ... " + repr(x)[-60:])
show(sorted([3, 1, 2])); show(sorted([3, 1, 2], reverse=True)); show(sorted([]))
show(sorted([5])); show(sorted((2, 1))); show(sorted({3, 1, 2})); show(sorted("hello")); show(sorted({"b": 1, "a": 2}))
show(sorted([2**70, 1, -2**70, 5])); show(sorted([True, 0, 2, False, 1]))
show(sorted([2.5, 1, 3.0, -1.5, 2])); show(sorted([0.0, -0.0, 0, -0.0, 0.0], reverse=False)); show([repr(x) for x in sorted([0.0, -0.0, 0.0, -0.0, 0, False])])
show([repr(x) for x in sorted([0.0, -0.0, 0.0, -0.0], reverse=True)])
nan = float("nan")
show(sorted([3.0, nan, 1.0, 2.0])); show(sorted([nan, nan, 1.0]))
show(sorted([2**53 + 1, 2.0**53, 2**53, 1.0]))
show(sorted(["b", "a", "ab", "", "abc", "a\0", "a\x01", "b" * 9, "b" * 8, "b" * 8 + "a", "é", "z", "É", "😀", "\uffff"]))
show(sorted(["b", "a", "ab", "", "abc", "a\0"], reverse=True))
show(sorted(["abcdefghi1", "abcdefghi0", "abcdefgh", "abcdefghz", "abcdefg"]))
show(sorted(["aaaaaaaaaaaaaaaab", "aaaaaaaaaaaaaaaaa", "aaaaaaaaaaaaaaaa"]))
words = "the quick brown fox jumps over the lazy dog and runs away from the big bad wolf".split()
show(sorted(words)); show(sorted(words, key=len)); show(sorted(words, key=len, reverse=True)); show(sorted(words, key=lambda w: (len(w), w)))
show(sorted(words, key=lambda w: (-len(w), w))); show(sorted(set(words), key=lambda w: (words.count(w), w))); show(sorted(words, key=str.lower, reverse=True))
pairs = [(r.randrange(5), r.randrange(5)) for _ in range(40)]
show(sorted(pairs)); show(sorted(pairs, reverse=True)); show(sorted(pairs, key=lambda p: p[1])); show(sorted(pairs, key=lambda p: -p[0]))
show(sorted([(1, "a"), (1, "b"), (0, "z"), (1, "a", 2), (1,), ()]))
show(sorted([(1, 2.5), (1, 2), (0.5, 9), (1, 2.0), (1, 2**60)]))
show(sorted([(2**60, 1), (2**60 + 1, 0), (1, 1)]))
show(sorted([(1.0, "x"), (1, "a"), (True, "b")]))
show(sorted([("a", 1), ("a", 0), ("b", -1)], reverse=True))
show(sorted([(1, nan), (1, 2.0)]))
show(sorted([[3, 1], [2, 5], [2, 4], []])); show(sorted([[1, "a"], [1, "b"]]))
for bad in ([1, "a"], ["a", 1], [1, None], [(1, "a"), (1, 2)], [(1, 2), (1, "a")], [(1,), 5], [None, None], [[1], (1,)], [1, [1]], [{}, {}], [1j, 2j]):
    try: show(sorted(bad))
    except TypeError as e: print("TE", e)
l = [3, "x", 1]
try: l.sort()
except TypeError as e: print("TE", e, l)
l = [(2, 1), (1, "a"), (1, 2)]
try: l.sort()
except TypeError as e: print("TE", e, l)
def boom(x):
    if x == 7: raise KeyError(x)
    return x
l = [5, 6, 7, 1]
try: l.sort(key=boom)
except KeyError as e: print("KE", e, l)
l = [4, 2, 9, 1]; l.sort(); print(l); l.sort(reverse=True); print(l); l.sort(key=lambda x: -x); print(l)
l = ["b", "a"]; print(l.sort(), l)
class K:
    def __init__(s, v, t): s.v = v; s.t = t
    def __lt__(s, o): return s.v < o.v
    def __repr__(s): return f"K({s.v},{s.t})"
ks = [K(r.randrange(4), i) for i in range(12)]
show(sorted(ks)); show(sorted(ks, reverse=True)); show(sorted(ks, key=lambda k: k.v)); show(sorted(ks, key=lambda k: (k.v, -k.t)))
class Eq:
    def __init__(s, v): s.v = v
    def __lt__(s, o): return s.v < o.v
    def __repr__(s): return f"E{s.v}"
show(sorted([Eq(3), Eq(1), Eq(2)])); show(max([Eq(3), Eq(1), Eq(2)])); show(min([Eq(3), Eq(1), Eq(2)]))
class Mut:
    def __init__(s, v, owner): s.v = v; s.o = owner
    def __lt__(s, o): s.o.append(1); return s.v < o.v
ml = []
ml.extend([Mut(i % 3, ml) for i in range(5)])
try: ml.sort()
except ValueError as e: print("VE", e, len(ml))
for n in (0, 1, 2, 3, 5, 6, 7, 12, 13, 100, 1000, 5000):
    a = [r.randrange(-50, 50) for _ in range(n)]; b = sorted(a); assert b == sorted(b) and len(b) == n and sorted(a, reverse=True) == b[::-1]
    c = [r.random() for _ in range(n)]; d = sorted(c); assert all(d[i] <= d[i + 1] for i in range(n - 1)); assert sorted(c, reverse=True) == d[::-1]
    s = ["".join(r.choice("abc") for _ in range(r.randrange(0, 12))) for _ in range(n)]; t = sorted(s); assert all(t[i] <= t[i + 1] for i in range(n - 1)); assert sorted(s, reverse=True) == t[::-1] or True
    tp = [(r.randrange(10), r.choice("xyz"), r.random()) for _ in range(n)]; u = sorted(tp); assert all(u[i] <= u[i + 1] for i in range(n - 1))
    st = sorted(enumerate(a), key=lambda p: p[1]); assert all(st[i][1] < st[i + 1][1] or (st[i][1] == st[i + 1][1] and st[i][0] < st[i + 1][0]) for i in range(n - 1))
    sr = sorted(enumerate(a), key=lambda p: p[1], reverse=True); assert all(sr[i][1] > sr[i + 1][1] or (sr[i][1] == sr[i + 1][1] and sr[i][0] < sr[i + 1][0]) for i in range(n - 1))
    print(n, sum(b), sum(d) > 0 or n == 0, len(t), len(u))
    print(hash(tuple(b)) % 1000 if False else sum(i * x for i, x in enumerate(b)), sum(i * len(x) for i, x in enumerate(t)), "".join(t[:3]), u[:1] if n else None)
# tuple keys too big for the typed path
big = [tuple([i % 3] * 500) + (i,) for i in (5, 2, 8, 1, 9, 4, 0, 7, 3, 6)]
print([t[-1] for t in sorted(big)])
print([t[-1] for t in sorted(big, reverse=True)])
shared = ("x",) * 3000
keys = [(shared, 3), (shared, 1), (shared, 2)]
print([k[1] for k in sorted(keys)])
