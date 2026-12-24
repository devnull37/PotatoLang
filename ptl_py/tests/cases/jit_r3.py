# set operations with __eq__ and __hash__ of the program
G = ["g", "h"]
class K:
    def __init__(self, v): self.v = v
    def __hash__(self): return 7
    def __eq__(self, o):
        global G
        G = ["n" + str(self.v), "m" + str(self.v)]
        return self.v == o.v
def work(n, p, q):
    a = G[0]
    x = p.union(q)
    y = [n, n]
    z = [n + 1, n + 1]
    return a + G[1] + str(y[0]) + str(len(x))
t = 0
last = None
for i in range(600):
    last = work(i, {K(i), K(i + 1)}, {K(i + 1), K(i + 2)})
    t += len(last)
print(t, last)
G = ["g", "h"]
class K:
    def __init__(self, v): self.v = v
    def __hash__(self): return 7
    def __eq__(self, o):
        global G
        G = ["n" + str(self.v), "m" + str(self.v)]
        return self is o
def work(n, p):
    a = G[0]
    x = p.get(7, n)
    y = [n, n]
    z = [n + 1, n + 1]
    return a + G[1] + str(y[0]) + str(x)
t = 0
last = None
for i in range(600):
    last = work(i, {K(i): 1, K(i + 1): 2})
    t += len(last)
print(t, last)
