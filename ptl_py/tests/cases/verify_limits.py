import functools
import re
from collections.abc import Sequence
from dataclasses import InitVar, dataclass, field
from datetime import date, datetime, timedelta
from decimal import Decimal
from fractions import Fraction
from typing import Annotated, Any, ClassVar, Literal, NotRequired, Required, TypedDict

from ptl_verify import Between, From, Len, Model, Where, assume, check, ensures, requires, _mutants, _job, _load


def text(report): return re.sub(r'\w+\.py:', 'file:', str(report))


def show(func, **more):
    report = check(func, **more)
    print(text(report), report.replay or '')


# ---- limits
type Month = Annotated[int, range(1, 13)]


def seen(kind, test, runs=300):
    """Each value of `kind` passes `test`."""
    def prop(x): assert test(x), x
    prop.__annotations__ = {'x': kind}
    show(prop, runs=runs)


seen(Annotated[Month, Between(1, 3)], lambda x: 1 <= x <= 3)
seen(Annotated[Annotated[int, Between(0, 10)], Between(5, 100)], lambda x: 5 <= x <= 10)
seen(Annotated[int, range(0, 100, 5), Between(20, 40)], lambda x: x in (20, 25, 30, 35, 40))
seen(Annotated[int, range(0, 100, 5), range(0, 100, 3)], lambda x: x % 15 == 0 and 0 <= x < 100)
seen(Annotated[date, Between(date(2020, 1, 1), date(2020, 12, 31))], lambda x: x.year == 2020)
seen(Annotated[datetime, Between(datetime(2020, 1, 1, 12), datetime(2020, 1, 2))], lambda x: datetime(2020, 1, 1, 12) <= x <= datetime(2020, 1, 2))
seen(Annotated[timedelta, Between(timedelta(0), timedelta(hours=1))], lambda x: timedelta(0) <= x <= timedelta(hours=1))
seen(Annotated[Fraction, Between(0, 1)], lambda x: 0 <= x <= 1)
seen(Annotated[Fraction, Between(3)], lambda x: x >= 3)
seen(Annotated[Decimal, Between(Decimal('0.01'), 2)], lambda x: Decimal('0.01') <= x <= 2)


class Above:
    def __init__(self, gt=None, multiple_of=None): self.gt, self.multiple_of = gt, multiple_of


seen(Annotated[Decimal, Above(gt=0)], lambda x: x > 0)
seen(Annotated[float, Above(multiple_of=0.5)], lambda x: x * 2 == int(x * 2))
seen(Annotated[float, Between(0, float('inf'))], lambda x: x >= 0)
seen(Annotated[int, Between(0, float('inf'))], lambda x: x >= 0)
seen(Annotated[int | None, Between(0, 3)], lambda x: x is None or 0 <= x <= 3)
seen(Annotated[int | str, Between(0, 3), Len(1, 2)], lambda x: 0 <= x <= 3 if isinstance(x, int) else 1 <= len(x) <= 2)
seen(Annotated[str, Between(0, 3)], lambda x: True)
seen(Annotated[int, Len(2)], lambda x: True)


def atleast(k, n): return n >= k


seen(Annotated[int, functools.partial(atleast, 3)], lambda x: x >= 3)
seen(Annotated[Sequence[int], Len(2, 3)], lambda x: 2 <= len(x) <= 3)


# ---- small values stay inside the limits
def prop_even(n: Annotated[int, range(0, 10000)]): assert 0 <= n < 10000 and not (abs(n) > 5 and n % 2 == 0)
def prop_half(x: float): assert x < 11.5


for seed in range(12):
    print(check(prop_even, seed=seed).inputs, check(prop_half, seed=seed).inputs)


# ---- text that is not in the usual letters
def prop_escape(s: str): assert s != '\x1b['
def prop_nul(s: str): assert '\x00' not in s


for test in (prop_escape, prop_nul):
    report = check(test)
    print(text(report), report.replay, bool(check(test, replay=report.replay)))


# ---- types inside types
@dataclass
class H: v: Literal[1, 2] | bool
@dataclass
class I: v: H
@dataclass
class J: v: I
@dataclass
class K: v: J
@dataclass
class L: v: K
@dataclass
class M: v: L
@dataclass
class N: v: M


def prop_deep(n: N): assert n.v.v.v.v.v.v.v is not True


show(prop_deep)

type Expr = Add | Num


@dataclass
class Add: left: 'Expr'; right: 'Expr'
@dataclass
class Num: n: int


def value(e): return e.n if isinstance(e, Num) else value(e.left) + value(e.right)
def prop_expr(e: Expr): value(e)
def prop_no_add(e: Expr): assert not isinstance(e, Add)


show(prop_expr)
show(prop_no_add)


class TD(TypedDict):
    a: Required[bool]
    b: NotRequired[bool]


def prop_typed(t: TD): assert set(t) in ({'a'}, {'a', 'b'})
show(prop_typed)


@dataclass
class CV:
    k: ClassVar[int] = 3
    n: bool = False
    extra: InitVar[bool] = True
    def __post_init__(self, extra): self.m = extra


def prop_class_var(c: CV): assert c.k == 3 and c.m in (True, False)
show(prop_class_var)
def prop_generic[T](x: T, xs: list[T]): pass
show(prop_generic)


# ---- constructors that refuse values
@dataclass
class Range:
    low: Annotated[int, Between(0, 20)]
    high: Annotated[int, Between(0, 20)]
    def __post_init__(self):
        if self.low > self.high: raise ValueError('low > high')


@dataclass
class Broken:
    n: bool
    def __post_init__(self): raise KeyError('no')


def prop_range(r: Range): assert r.low <= r.high
def prop_broken(b: Broken): pass
show(prop_range)
show(prop_broken)


# ---- calls
def prop_position(a: bool, /, b: bool, *, c: bool): pass
show(prop_position)


@requires(lambda xs: all(x > 0 for x in xs))
def total(*xs: int) -> int: return sum(xs)
print(total(1, 2))
try: total(1, -2)
except AssertionError as e: print(e)


@ensures(lambda result, _limit=10: result < _limit)
@requires(lambda **kw: True)
def small(n: bool, **kw) -> int: return n + len(kw)
print(small(True, a=1))
show(small)
try: requires(lambda y: y)(small)
except TypeError as e: print(e)
try: small()
except TypeError as e: print(e)


@ensures(lambda result: True)
def maybe(n: Annotated[int, Between(0, 3)]) -> Annotated[int | None, Between(0, 3)]: return n or None
@ensures(lambda result: True)
def wrong(n: Annotated[int, Between(0, 3)]) -> Annotated[int | None, Between(0, 2)]: return n or None
show(maybe)
show(wrong)


@requires(lambda n: n > 0)
def prop_false(n: int): return n < 5
show(prop_false)
def prop_skip(n: int): assume(n > 5); assert False
print(check(prop_skip, replay='0'))
def test_lines():
    import sys
    sys.stdout.writelines(['a\n'])
show(test_lines)


# ---- models
class Items(Model):
    def init(self): return [0, 0]
    def actions(self, s): return ['inc']
    def step(self, s, a): return None
    def check(self, s): return s != [0, 0]
class Starts(Model):
    def inits(self): return [1, 5]
    def actions(self, s): return [1]
    def step(self, s, a): return s + a if s < 7 else None
class Same(Model):
    def init(self): return {'n': 0}
    def actions(self, s): return ['up']
    def step(self, s, a): s['n'] += 1; return s
@dataclass
class Hidden:
    n: int = field(repr=False)
class Parts(Model):
    def init(self): return Hidden(0)
    def actions(self, s): return ['up']
    def step(self, s, a): return Hidden(s.n + 1) if s.n < 9 else None
    def check(self, s): return s.n < 6
class Big(Model):
    def init(self): return 0
    def actions(self, s): return [1]
    def step(self, s, a): return s + 1
    def goal(self, s): return s == -1


for model in (Items, Starts, Same, Parts, Big): print(check(model))

# ---- changes to a source
SOURCE = '''
LIMIT: int = 5
OPS = {"+": 1}
def low(n: int) -> int:
    return n & 0xFF
def one(n: int) -> int: return n + 1
def note(n):
    found: int | None = None
    wide: int = n + 1
    return f"{OPS["+"] + 1}{n:>{n+1}} {{+}}" + 'a + b'
class Item:
    qty: Annotated[int, Between(1, 9)] = 3
    def __init__(self, a=1): self.a = a < 2
def test_low():
    assert low(3) == 3 + 0
def last(n): return n or 0
if __name__ == '__main__':
    print(low(3) + 1)
'''
for change in _mutants(SOURCE, 100, ['test_low']): print(change)
