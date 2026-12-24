# the same: machine code of __lt__ runs on the same part of the native stack as its caller
import heapq
class E:
    def __init__(self, v): self.v = v
    def __lt__(self, o):
        p = "p" + str(self.v); q = ["q", p]; r = {"r": q}
        return self.v < o.v and len(r) == 1
def pick(n): return ("s" + str(n)) if n & 1 else (n, "t" + str(n))
def work(n, h):
    s = pick(n); u = pick(n + 1); w = [s, u]
    x = heapq.heappop(h)
    return [s, u, w, x, n]
t = 0
last = None
for i in range(600):
    last = work(i, [0, E(i + 3), E(i + 2), i + 5, i + 6, i + 7, i + 8])
    t += len(str(last))
print(t, last)
