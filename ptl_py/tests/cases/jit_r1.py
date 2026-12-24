import heapq
G = [1, 2, 3]
class E:
    def __init__(self, v): self.v = v
    def __lt__(self, o):
        global G
        a = [self.v, o if isinstance(o, int) else o.v]
        b = str(a[0]) + "x"
        c = str(a[1]) + "y"
        G = [b, c]
        return a[0] < a[1]
    def __gt__(self, o):
        global G
        a = [self.v, o if isinstance(o, int) else o.v]
        G = [str(a[0]) + "z", str(a[1]) + "w"]
        return a[0] > a[1]
def work(n):
    s = "s" + str(n)
    t = [s, n]
    h = [0, E(n + 3), E(n + 2), n + 5, n + 6, n + 7]
    g = G
    x = heapq.heappop(h)
    u = [s, t, x]
    return (s, t, x, len(h), u, G)
def run():
    out = []
    for i in range(400):
        out.append(work(i))
    return out
r = run()
print(r[0], r[100], r[399])
k = 0
for q in r: k += len(q[0]) + len(q[1]) + q[3] + len(q[5][0])
print(k)
