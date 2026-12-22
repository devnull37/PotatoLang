g = [1, 2, 3]
def f():
    g[0] = 99
    return 0
print(g[f()])
