# ** in calls and displays, with the errors of each
def f(a, b=2, **k): return a + b + sum(k.values())
def one(n, k):
    d = {"x": n, **k, "y": 1}
    return f(n, **k), len(d), d
o = 0
for i in range(300):
    a, b, c = one(i, {"b": i, "c": 3} if i % 3 else {})
    o += a + b + c["x"]
print(o, c)
class M:
    def __init__(self, n): self.n = n
    def keys(self): return ["p", "q"][:self.n]
    def __getitem__(self, k): return len(k)
def two(m): return f(1, **m), {**m}
r = [two(M(i % 3)) for i in range(200)]
print(r[:3], r[-1])
def bad(k):
    try: return f(1, **{"z": 1}, **k)
    except TypeError as e: return str(e).split("() ")[-1]
def bad2(k):
    try: return {**k}
    except TypeError as e: return str(e).split("() ")[-1]
for k in ({"z": 2}, {1: 2}, 5, None, {"w": 5}):
    for _ in range(120): x, y = bad(k), bad2(k)
    print(x, "|", y)
def self_merge(d): return {**d, **d}
for _ in range(100): z = self_merge({"a": 1})
print(z)
