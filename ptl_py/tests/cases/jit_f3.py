class P:
    def __init__(self, x): self.x = x
    def m(self, k): return self.x + k
def fib(n): return n if n < 2 else fib(n-1) + fib(n-2)
def f(n):
    t = 0; d = {}; l = []
    for i in range(n):
        p = P(i); t += p.m(3); d[i % 50] = t; l.append(str(i))
        t += len(l[i % 9])
    return t, len(d)
print(f(20000), fib(18))
