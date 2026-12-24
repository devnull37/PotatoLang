# Subclasses of built-in containers with their own __getitem__ iterate as the container does.
class D(dict):
    def __getitem__(self, k): return "got " + str(k)
class L(list):
    def __getitem__(self, i): return -1
class T(tuple):
    def __getitem__(self, i): return -2
class S(str):
    def __getitem__(self, i): return "?"
d = D(a=1, b=2)
print(list(d), sorted(d), dict(d), d["zz"], [k for k in d], list(d.values()))
print(list(L([1, 2])), [x for x in L([3])], list(T((1, 2))), list(S("ab")))
class Old:
    def __getitem__(self, i):
        if i > 3: raise IndexError
        return i * i
print(list(Old()))
class K:
    n = 0
    def __init__(self, v): self.v = v
    def __hash__(self): K.n += 1; return hash(self.v)
    def __eq__(self, o): return self.v == o.v
m = {}
print(m.setdefault(K(1), 'x'), K.n, m.setdefault(K(1), 'y'), K.n, len(m))
class I(int):
    def __lt__(self, o): return True
    def __gt__(self, o): return False
print(max(I(1), I(2), I(3)), min(I(1), I(2), I(3)), max([I(5), I(9)]))
