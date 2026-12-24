class A:
    def __eq__(self, o):
        if o.__class__ is self.__class__: return 1
        return NotImplemented
class B(A): pass
a = A(); b = B()
def g(n):
    k = []
    for i in range(n): k.append(a == b)
    return k
r = g(60)
print([repr(x) for x in r[:3]])
def h(n):
    k = []
    for i in range(n):
        x = NotImplemented if i % 2 else Ellipsis
        k.append((x, NotImplemented))
        y = {"a": NotImplemented}; k.append(y["a"])
    return k[-3:]
print(h(50))
def fail(n):
    big = [1] * 50; t = "x" * n; u = {}; v = (big, t)
    if n % 3 == 0: raise ValueError(len(big) + len(t) + len(v))
    return len(u)
def many(n):
    c = 0; m = set()
    for i in range(n):
        try: fail(i)
        except ValueError as e: c += e.args[0]; m.add(e.__traceback__.tb_lineno)
    return c, m
print(many(300))
