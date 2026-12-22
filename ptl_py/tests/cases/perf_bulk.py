# bulk copies of dicts, sets and iterators
d = {"a": 1, "b": [2], 3: "c", (4, 5): None}
print(list(d), tuple(d.keys()), list(d.values()), list(d.items()))
s = {3, 1, 2, "x"}
print(sorted(list(s), key=repr), sorted(tuple(frozenset(s)), key=repr))
del d["b"]
print(list(d), list(d.items()))
e = {}
print(list(e), list(e.values()), list(e.items()), list(set()))

# iterators are used up by a copy
x = [1, 2, 3, 4]
i = iter(x)
print(next(i), list(i), list(i), next(i, "done"))
x.append(5)
print(list(i))
r = reversed(x)
print(next(r), list(r), list(r))
t = iter((1, 2, 3))
next(t)
print(tuple(t), tuple(t))
g = iter(range(10, 0, -3))
print(next(g), list(g), list(g))
big = iter(range(5))
print(sum(big), list(big))

# a list that got shorter
y = [1, 2, 3, 4, 5]
j = iter(y)
next(j), next(j), next(j)
del y[1:]
print(list(j), next(j, "end"))
k = reversed([1, 2, 3, 4, 5])
z = list(range(6))
m = reversed(z)
next(m)
del z[2:]
print(list(m), next(m, "end"))

# merge into a dict that has keys
a = {"one": 1, "two": 2, 3: 3}
b = {"two": 22, "new": [1], 3: 33, 4.0: "four", True: "t"}
a.update(b)
print(a, list(a))
print(a | {"z": 0}, {**a, **b, "last": 1})
c = dict(a, one=100, extra=0)
print(c)
c.update(c)
print(c)

# keys that need Python code
class K:
    log = []
    def __init__(self, n): self.n = n
    def __hash__(self): return 7
    def __eq__(self, o):
        K.log.append((self.n, getattr(o, "n", o)))
        return isinstance(o, K) and o.n == self.n
    def __repr__(self): return f"K({self.n})"

p = {K(1): "a", 7: "seven"}
q = {K(1): "b", K(2): "c", "s": 0}
K.log.clear()
p.update(q)
print(p, len(K.log) > 0)

# pairs from zip, items and enumerate
print(dict(zip("abc", range(3))), dict(zip("abcd", [1, 2])), dict(zip([1, 2], "abcd")))
print(dict(enumerate("xyz")), dict(enumerate([], 4)))
print(dict({"k": 1}.items()), dict(zip("aa", [1, 2])))
f = {"a": 0}
f.update(zip("abc", [9, 8, 7]))
print(f)
f.update(f.items())
print(f)
try:
    f.update(zip(["zz"], [1]), extra=2)
    print(f)
    g = {1: 2}
    g.update((k + 10, v) for k, v in g.items())
except RuntimeError as err:
    print("RuntimeError", err)
try:
    h = dict(zip([1], [2], [3]))
except ValueError as err:
    print("ValueError", err)
try:
    h = dict(zip([[1]], [2]))
except TypeError as err:
    print("TypeError", err)
it = zip([1, 2, 3], [4])
print(dict(it), list(it))
w = [1, 2, 3, 4]
u = iter(w)
print(dict(zip(u, [10])), list(u))
