# generator expressions that the call around them consumes
import collections, traceback
xs = [3, 1, 4, 1, 5, 9, 2, 6]
def gen(n):
    for i in range(n): yield i
print(sum(x for x in xs), sum(x * 0.1 for x in xs), sum((x for x in xs), 10), sum((x for x in xs), start=0.5), sum(x > 2 for x in xs))
print(sum(([x] for x in xs), []), sum(((x,) for x in xs[:2]), ()), sum(10 ** 18 * x for x in xs), sum(x for x in []))
print(sum([0.1] * 10), sum(0.1 for _ in range(10)), sum(v for v in (1e100, 1.0, -1e100)), sum(v for v in (1, 2.5, True, 1e16, 1.0, -1e16)))
print(any(x > 8 for x in xs), any(x > 9 for x in xs), all(x > 0 for x in xs), all(x > 1 for x in xs), any(x for x in []), all(x for x in []))
print(any(x > 3 and x < 5 for x in xs), all(x > 0 or x < -5 for x in xs), all(not x > 9 for x in xs))
print(min(x for x in xs), max(x for x in xs), min((x for x in []), default=7), max((-x for x in xs), default=None), max(str(x) for x in xs))
print(next((x for x in xs if x > 3), None), next((x for x in xs if x > 30), "none"), next((a * b for a in xs for b in xs if a * b > 50), 0))
print(list(x * 2 for x in xs), tuple(x for x in xs if x % 2), set(x % 3 for x in xs), sorted(frozenset(x % 4 for x in xs)))
print(sorted(x * x for x in xs), sorted((x for x in xs), reverse=True), sorted((x for x in xs), key=lambda v: -v), sorted((str(x) for x in xs), key=int, reverse=True))
print(dict((x, x * x) for x in xs), dict((k, v) for v, k in enumerate("abca")), ",".join(str(x) for x in xs), "-".join(c for c in "abc" if c != "b"))
print(sum(sum(y for y in range(x)) for x in xs), max(max(a * b for b in xs) for a in xs), any(any(c == "z" for c in w) for w in ("ab", "cz")))
def first_big(limit):
    if any((hit := x) > limit for x in xs): return hit
    return None
print(first_big(4), first_big(40))
def cells():
    fs = list((lambda: x) for x in xs[:3])
    k = 10
    gs = tuple((lambda y=x: y + k) for x in xs[:3])
    k = 20
    return [f() for f in fs], [g() for g in gs]
print(cells())
class A:
    base = [1, 2, 3]
    total = sum(x for x in base)
    names = ",".join(str(x) for x in base)
    def m(self): return sum(self.base[i] * i for i in range(3))
print(A.total, A.names, A().m())
def errs():
    out = []
    for f in (lambda: sum(1 / x for x in (1, 0)), lambda: max(x for x in []), lambda: min(x for x in ()), lambda: sum(x for x in ("a", "b")), lambda: ",".join(x for x in (1, 2)), lambda: max(x for x in (1, "a")), lambda: list(next(iter([])) for _ in range(2)),
              lambda: set([x] for x in (1, 2)), lambda: dict(([x], 1) for x in (1, 2)), lambda: any(undefined for x in (1,)), lambda: next((x for x in 5), None), lambda: sum(x for x in xs for y in x), lambda: all(x.foo for x in xs), lambda: sorted((x for x in (1, None)))):
        try: out.append(f())
        except Exception as e:
            names = [(t.name, t.lineno) for t in traceback.extract_tb(e.__traceback__)]
            out.append((type(e).__name__, str(e), type(e.__cause__).__name__, names))
    return out
for r in errs(): print(r)
def deep(n): return 0 if n == 0 else 1 + max(deep(n - 1) for _ in range(1))
print(deep(100))
def lazy():
    log = []
    def note(x): log.append(x); return x
    a = any(note(x) > 2 for x in (1, 2, 3, 4)); b = next((x for x in map(note, (5, 6, 7)) if x == 6), None)
    c = all(note(x) < 9 for x in (8, 9, 10))
    return a, b, c, log
print(lazy())
def order():
    log = []
    def n(x, v): log.append(x); return v
    sorted((n("item", x) for x in n("iter", [2, 1])), key=n("key", None), reverse=n("rev", True))
    max((n("i2", x) for x in n("it2", [])), default=n("d", 1)); next((n("i3", x) for x in n("it3", [1])), n("d3", 1))
    return log
print(order())
def shadow(sum): return sum(x for x in (1, 2))
print(shadow(list))
class J:
    def join(self, it): return type(it).__name__ in ("generator", "list_iterator"), [x for x in it]
print(J().join(x for x in (1, 2)))
def loop(n):
    t = 0; f = 0.0; m = 0; b = 0
    for i in range(n):
        t += sum(j * i for j in range(5)); f += sum(j * 0.5 for j in range(4)); m = max(m, max((i * j) % 7 for j in range(5)))
        b += any(j == i % 9 for j in range(6)); b += all(j < 5 for j in range(i % 7)); t += len(list(j for j in range(3))) + len({*(j % 2 for j in range(3))})
        t += min((j - i for j in range(3)), default=0) + next((j for j in range(9) if j > i % 5), 0) + len(",".join(str(j) for j in range(3)))
    return t, f, m, b
print(loop(1500))
try: print(sum(1 // (x - 2) for x in range(5)))
except ZeroDivisionError: print(traceback.format_exc().replace(__file__, "F") if 0 else "zero")
print(sum(x for x in gen(5)), max(x for x in gen(5)), list(x for x in gen(3) if x))
