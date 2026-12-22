G = ["g", "h"]
class K:
    def __init__(self, v): self.v = v
    def __hash__(self): return 7
    def __eq__(self, o):
        global G
        G = ["n" + str(self.v), "m" + str(self.v)]
        return self.v == o.v
def work(n, l):
    r = ""
    for p, q in l:
        a = G[0]
        x = p - q
        y = [n, n]
        z = [n + 1, n + 1]
        r = a + G[1] + str(y[0]) + r
    return r
t = 0
last = None
for i in range(400):
    last = work(i, [(i, 3), ({K(i), K(i + 1)}, {K(i + 1), K(i + 2)}), (2, 1)])
    t += len(last)
print(t, last)
