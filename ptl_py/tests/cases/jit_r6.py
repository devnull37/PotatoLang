# a finalizer that appears late
log = []
class D:
    def __init__(self, n): self.n = n
def h(d): return d.n
def loop(n):
    for i in range(n):
        v = h(D(i))
        log.append(v)
loop(300)
setattr(D, "__" + "del__", lambda self: log.append(-self.n))
loop(20)
print(log[-45:])
exec("""class D3:
    def __init__(self, n): self.n = n
    def __del__(self): log.append(("late", self.n))
""")
def loop2(n):
    for i in range(n):
        h(D3(i))
        log.append(i)
loop2(60)
print(log[-6:])
