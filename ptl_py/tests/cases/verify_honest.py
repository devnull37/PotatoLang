"""Answers of `check` that must not promise too much."""
import re
from functools import partial
from typing import *
from collections import OrderedDict, deque
from dataclasses import dataclass
from decimal import Decimal
from datetime import date, time, datetime, timedelta
from enum import Flag, IntFlag
from ptl_verify import *

def show(*tests, **kw):
    for t in tests:
        r = check(t, **kw)
        print(r.status, re.sub(r'\w+\.py:', 'line ', str(r)))

def test_gen():
    yield 1
    assert False
async def test_agen():
    yield 1
    assert False
@ensures(lambda result: result is not None)
def gen(n: int):
    if n > 3:
        raise RuntimeError('seen')
    yield n
@requires(lambda n: n >= 0)
async def agen(n: int):
    yield n
    assert n < 5
show(test_gen, test_agen, gen, agen)

class Pm(Flag):
    R = 1
    W = 2
    X = 4
def prop_dec(d: Annotated[Decimal, Between(0, 1)]):
    assert d * 100 == int(d * 100)
def prop_dec2(d: Annotated[Decimal, Between(Decimal('0.001'), Decimal('0.002'))]):
    assert Decimal('0.001') <= d <= Decimal('0.002')
def prop_td(t: Annotated[timedelta, Between(timedelta(0), timedelta(seconds=5))]):
    assert t.microseconds == 0
def prop_time(t: time):
    assert t.microsecond == 0
def prop_time2(t: Annotated[time, Between(time(9), time(9, 0, 30))]):
    assert time(9) <= t <= time(9, 0, 30)
def prop_dt(t: datetime):
    assert t.microsecond == 0
def prop_old(d: Annotated[date, Between(None, date(1979, 1, 1))]):
    assert d.year >= 1000
def prop_day(d: Annotated[date, Between(date(1979, 1, 1), date(1979, 1, 9))]):
    assert d.year == 1979
def prop_flag(p: Pm):
    assert p != Pm.R | Pm.W
def prop_flag2(p: Pm):
    assert p in Pm.R | Pm.W | Pm.X
show(prop_dec, prop_dec2, prop_td, prop_time, prop_time2, prop_dt, prop_old, prop_day, prop_flag, prop_flag2)

class Lru(Model):
    def init(self): return OrderedDict(a=1, b=1)
    def actions(self, s): return ['a', 'b']
    def step(self, s, k):
        s = OrderedDict(s); s.move_to_end(k); return s
    def check(self, s): return next(iter(s)) == 'a'
class Base:
    __slots__ = ('x',)
    def __eq__(self, o): return (self.x, self.y) == (o.x, o.y)
class State(Base):
    __slots__ = ('y',)
    def __init__(self, x, y): self.x = x; self.y = y
    def __repr__(self): return f'S({self.x}, {self.y})'
class M(Model):
    def init(self): return State(0, 0)
    def actions(self, s): return ['inc']
    def step(self, s, a): return State(s.x + 1, s.y) if s.x < 5 else None
    def check(self, s): return s.x != 3
class L(list):
    n = 0
class M2(Model):
    def init(self): return L()
    def actions(self, s): return ['inc']
    def step(self, s, a):
        t = L(s); t.n = s.n + 1; return t if t.n < 6 else None
    def check(self, s): return s.n & 3 != 3
class Dq(Model):
    def init(self): return deque([1, [2], 3])
    def actions(self, s): return [1]
    def step(self, s, a): s = deque(s); s.rotate(); return s
    def check(self, s): return len(s)
class Empty(Model):
    def inits(self): return []
    def actions(self, s): return [1]
    def step(self, s, a): return s
    def check(self, s): return False
class Zero(Model):
    def init(self): return 1
    def actions(self, s): return [1]
    def step(self, s, a): return (s + 1) % 4
    def check(self, s): return s & 3
class NoneOk(Zero):
    def check(self, s): pass
show(Lru, M, M2, Dq, Empty, Zero, NoneOk)

@ensures(lambda result: result == 0)
def total(*xs: int) -> int:
    return sum(xs)
def prop_star(*xs: int):
    assert not xs
def prop_all(a: int, b=2, *xs: bool, c: bool, **kw: int):
    assert len(xs) < 2 or not c or len(kw) < 1 or b != 2
def prop_pos(a: int, /, *, z: bool = True, **a_kw: str):
    assert not a_kw or a < 3
@ensures(lambda xs, kw, result: result == len(xs) + len(kw))
def count(*xs: int, **kw: int):
    return len(xs) + len(kw)
def prop_plain(n: bool, *xs): pass
def build(*xs: Annotated[int, range(3)]): return list(xs)
def prop_from(v: Annotated[list, From(build)]): assert sum(v) < 4
class TD(TypedDict):
    q: bool
def prop_un(**kw: Unpack[TD]): assert not kw['q']
show(total, prop_star, prop_all, prop_pos, count, prop_plain, prop_from, prop_un)
class bool_:
    """Like the result of a comparison in NumPy."""
    def __init__(self, value):
        self.value = value
    def __bool__(self):
        return self.value
def prop_np(n: int): return bool_(n < 0)
show(prop_np)
A = TypeVar('A', bool, str)
def prop_tv(a: A): assert isinstance(a, bool)
show(prop_tv)


def add(a: int, b: int, c: bool): assert a < 3 or b != 5
class Call:
    def __call__(self, n: int): assert n < 4
for one in (partial(add, b=5), partial(add, 1), partial(add, 3, 5, True), Call()):
    print(re.sub(r'\w+\.py:', 'line ', str(check(one, name='one'))))
