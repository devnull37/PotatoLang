# loops over pairs, copies of dicts and sets, attributes that may be missing
from collections import defaultdict, OrderedDict

def show(f):
    try:
        print(f.__name__, f())
    except Exception as e:
        print(f.__name__, type(e).__name__, e)

def basic():
    out = []
    for a, b in zip([1, 2, 3], "xyz"): out.append((b, a))
    for i, c in enumerate("añ😀", 5): out.append((i, c))
    for k, v in {"p": 1, "q": 2}.items(): out.append(k * v)
    for [a, b] in [[1, 2], (3, 4), "56", {7: 0, 8: 0}]: out.append(a)
    for a, b in ((x, x * x) for x in range(3)): out.append(b)
    return out
show(basic)

def last_values():
    a = b = "none"
    for a, b in []: pass
    x = (a, b)
    for a, b in zip([1, 2], [3]): pass
    return x, a, b
show(last_values)

def shorter_second():
    x, y = iter([1, 2, 3, 4]), iter([10])
    got = [(a, b) for a, b in zip(x, y)]
    return got, list(x), list(y)
show(shorter_second)

def shorter_first():
    x, y = iter([1]), iter([10, 20, 30])
    got = [(a, b) for a, b in zip(x, y)]
    return got, list(x), list(y)
show(shorter_first)

def same_iterator():
    it = iter(range(7))
    got = []
    for a, b in zip(it, it): got.append(a * 10 + b)
    return got, list(it)
show(same_iterator)

def strict():
    got = []
    try:
        for a, b in zip([1, 2], [3], strict=True): got.append(a)
    except ValueError as e: got.append(str(e))
    try:
        for a, b in zip([1], [3, 4], strict=True): got.append(a)
    except ValueError as e: got.append(str(e))
    return got
show(strict)

def finished_stays_finished():
    L, M = [1], [2]
    z = zip(L, M)
    e = enumerate(L)
    for a, b in z: pass
    for i, v in e: pass
    L.append(5); M.append(6)
    return list(z), list(e), next(z, "end")
show(finished_stays_finished)

def second_list_ends():
    L, M = [1, 2, 3], [2]
    m = iter(M)
    z = zip(L, m)
    for a, b in z: pass
    M.append(6)
    return list(z), list(m)
show(second_list_ends)

def grows():
    L, n = [1, 2], 0
    for i, v in enumerate(L):
        if v < 6: L.append(v + 2)
        n += i
    return L, n
show(grows)

def dict_changes():
    d = {1: 2, 3: 4}
    for k, v in d.items(): d[k + 10] = v
show(dict_changes)

def dict_values_change():
    d = {1: 2, 3: 4}
    for k, v in d.items(): d[k] = v + 1
    return d
show(dict_values_change)

def zip_dict_changes():
    d = {1: 2, 3: 4}
    for k, i in zip(d, range(5)): d.pop(k)
show(zip_dict_changes)

def too_many():
    for a, b in [(1, 2, 3)]: pass
show(too_many)
def too_few():
    for a, b in [[1]]: pass
show(too_few)
def not_iterable():
    for a, b in [1]: pass
show(not_iterable)
def not_iterable_enumerate():
    for i, (a, b) in enumerate([(1, 2), 3]): pass
show(not_iterable_enumerate)

def kept_on_failure():
    a = b = 0
    try:
        for a, b in [(1, 2), (3,)]: pass
    except ValueError: pass
    return a, b
show(kept_on_failure)

def same_name():
    for a, a in [(1, 2)]: pass
    return a
show(same_name)

class Box: pass
def order_of_targets():
    o = first = Box()
    p = Box()
    for o.x, o in [(1, p), (2, None)]: pass
    L = [0, 0, 0]
    for i, L[i] in enumerate("abc"): pass
    k = 0
    for L[k], k in [("first", 2), ("second", 1)]: pass
    return first.x, p.x, L, k
show(order_of_targets)

def cells():
    fs = []
    for a, b in zip(range(2), range(2)): fs.append(lambda: (a, b))
    return [f() for f in fs]
show(cells)

def nested():
    return [(i, a, b) for i, (a, b) in enumerate(zip("ab", {"k": 1, "l": 2}.values()))]
show(nested)

def comps():
    return {v: k for k, v in {"a": 1, "b": 2}.items()}, {(b, a) for a, b in zip([1], [2])}, sum(a * b for a, b in enumerate([5, 6, 7]))
show(comps)

for gk, gv in {"g": 1, "h": 2}.items(): pass
print(gk, gv)

class It:
    def __init__(self): self.n = 0
    def __iter__(self): return self
    def __next__(self):
        self.n += 1
        if self.n > 2: raise StopIteration
        return self.n, -self.n
print([a + b * 2 for a, b in It()])

class D(dict):
    def items(self): return [("own", "items")]
for a, b in D(x=1).items(): print(a, b)
def self_zip():
    L = []
    z = zip(L, [1, 2])
    L.append(z)
    for a, b in z: return a is z, b
show(self_zip)

# dict copies
src = {i: str(i) for i in range(20)}
for i in range(0, 20, 3): del src[i]
c = dict(src); src[1] = "changed"; src["new"] = 1
print(c, len(c), 0 in c, 1 in c, c[1], "new" in c)
c[0] = "back"
print(list(c)[-1], list({**c, 1: 2}.items())[:3])
class K:
    def __init__(self, v): self.v = v
    def __hash__(self): return 1
    def __eq__(self, o): return isinstance(o, K) and self.v == o.v
kd = dict({K(1): "a", K(2): "b"})
print(kd[K(2)], K(3) in kd)
dd = defaultdict(list, {"a": [1]}); e = dict(dd)
try: e["zz"]
except KeyError as x: print("KeyError", x, type(e).__name__)
f = defaultdict(int); f.update(src); print(f["nothing"], len(f))
od = OrderedDict(c); od.move_to_end(1); print(list(od)[-1], type(od).__name__)
s = {"a": 1}; s.update(s); print(s, {**s, **{"b": 2}, **{}})
g = {}; g.update(globals()); g["gk"] = "copy"; print(gk, g["gk"])
globals().update({"made": 3}); print(made)
u = globals(); u["made"] = 4; print(made); u.update(dict(made=5)); print(made); del u["made"]
try: made
except NameError as x: print(x)
cyc = {}; cyc["me"] = cyc; cc = dict(cyc); print(cc["me"] is cyc, cc)
class DK(dict):
    def keys(self): return ["only"]
    def __getitem__(self, k): return "got " + k
print(dict(DK(a=1)), {**DK(a=1)})

# sets of lists
print(sorted(set([3, 1, 3, 2, 1])), len(set([1, 1.0, True, "1", K(1), K(1), None])), set(["b"] * 3))
try: set([1, [2]])
except TypeError as x: print(x)

# attributes that may be missing
class P:
    c = 1
    def __init__(self): self.x = 1
    @property
    def bad(self): return self.nothing
    @property
    def other(self): raise ValueError("no")
class G(P):
    def __getattr__(self, n):
        if n == "dyn": return 5
        raise AttributeError(n)
class S:
    __slots__ = ("a", "b")
p, q, r = P(), G(), S(); r.a = 1
print([hasattr(p, n) for n in ("x", "c", "bad", "zz", "__class__", "__dict__", "__eq__", "__init__", "__doc__", "__module__", "__len__")])
print([hasattr(q, n) for n in ("x", "dyn", "zz")], [hasattr(r, n) for n in ("a", "b", "c", "__dict__")])
print(getattr(p, "zz", "default"), getattr(p, "bad", "default"), getattr(p, "x", 0), getattr(p, "c", 0), getattr(5, "real", 0), getattr(5, "zz", 0))
try: hasattr(p, "other")
except ValueError as x: print("ValueError", x)
p.zz = 1; print(hasattr(p, "zz")); del p.zz; print(hasattr(p, "zz"))
print("a" == "a", "a" != "a", "a" != "b", "é" == "e\u0301", b"ab" + b"" + b"c", bytearray(b"x") + b"y", b"x" + bytearray(b"y"))
if "a" != "a": print("wrong")
class DI(DK):
    def __iter__(self): return iter(["z"])
def kw(**k): return k
print(dict(DI(a=1)), {**DI(a=1)}, kw(**DI(a=1)), kw(**DK(a=1)))
