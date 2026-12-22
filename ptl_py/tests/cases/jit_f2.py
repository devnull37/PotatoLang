def g(a, b): return a + b
def f(n):
    t = 0
    for i in range(n):
        t = g(t, i)
        if t > 1000000: t = 0
    return t
print(f(20000))
