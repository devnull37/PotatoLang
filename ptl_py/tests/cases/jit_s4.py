# results of calls in a program with finalizers: what is let go runs code of its own
def g():
    try:
        yield 1
    finally:
        log.append("end")
log = []
class T(type):
    def __new__(m, *a, **k):
        c = super().__new__(m, *a, **k)
        id(c)
        return c
class R:
    def __init__(self, n): self.n = n
    def __del__(self): log.append([str(self.n)] * 2)
def take(x, **k): return (k, x.n)
def use(n):
    k = {"a": n, "b": [n] * 3}
    t = take(R(n), **k)
    u = T("a", (), {"v": n}, **{})
    return t, u.v
o = []
for i in range(300): o.append(use(i))
print(o[:2], o[-1], len(log), log[-1])
it = [g() for _ in range(5)]
for x in it: next(x)
del it, x
print(log[-1])
