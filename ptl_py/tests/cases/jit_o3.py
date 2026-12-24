from enum import Enum, IntEnum
class Color(Enum):
    RED = 1
    GREEN = 2
class P(IntEnum):
    LO = 1
    HI = 5
class Cfg:
    limit = 10; names = ['a']; f = 2.5
    count = 0
    @staticmethod
    def add(a, b=3): return a + b
    @classmethod
    def make(cls, x): o = cls(x); cls.count += 1; return o
    def __init__(self, x): self.x = x
    def get(self): return self.x
    @classmethod
    def total(cls, *a): return len(a) + cls.count
class Sub(Cfg):
    limit = 20
def loop(n):
    t = 0
    for i in range(n):
        c = Color.RED if i & 1 else Color.GREEN
        if c is Color.RED: t += 1
        if c == Color.GREEN: t += 2
        t += Cfg.limit + Sub.limit + len(Cfg.names) + int(Cfg.f)
        t += P.HI + (1 if i > P.LO else 0)
        t += Cfg.add(i) + Cfg.add(1, 2) + Sub.add(i, i)
        o = Cfg.make(i); q = Sub.make(2)
        t += Cfg.get(o) + o.get() + o.add(4) + q.limit + Cfg.total(1, 2)
        Cfg.limit = i & 7
    return t, Cfg.count, Sub.count
print(loop(9000))
def which(c, n):
    t = 0
    for i in range(n): t += c.make(i).x + c.limit
    return t
print(which(Cfg, 9000), which(Sub, 9000), which(Cfg, 9000))
Cfg.add = lambda a, b=1: a * b
print(loop(9000))
def miss(n):
    t = 0
    for i in range(n):
        try: t += Cfg.nope
        except AttributeError as e: t += len(str(e))
    return t
print(miss(5000))
