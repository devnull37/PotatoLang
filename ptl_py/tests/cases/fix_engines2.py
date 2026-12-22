g = [1, 2, 3]
def f():
    g[1] = 9
    return True
def h():
    return [x for x in g if f()]
print(h())
