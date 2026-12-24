# `ptl_verify` gives the same report in CPython and here (without the async part, which needs our event loop)
from dataclasses import dataclass
from enum import Enum
from typing import Annotated, Literal, Optional
from ptl_verify import Between, From, Len, Model, Where, assume, check, ensures, requires, verify

type Month = Annotated[int, range(1, 13)]
type Percent = Annotated[int, range(0, 101)]

def days(month: int, leap: bool) -> int:
    if month == 2:
        return 29 if leap else 28
    return 31 if month in (1, 3, 5, 7, 8, 10, 12) else 30

def prop_days(month: Month, leap: bool):
    assert 28 <= days(month, leap) <= 31

def prop_sort(xs: list[int]):
    assert sorted(sorted(xs)) == sorted(xs)

def prop_bad_sum(xs: list[int]):
    assert sum(xs) < 100

def prop_magic(n: int):
    if n == 123457:
        raise ValueError('found it')

def prop_text(s: str):
    return 'x' not in s

def prop_strip(s: str):
    assert len(s) < 3 or ' ' in s

def prop_float(a: float, b: float):
    assert (a + b) - b == a

def prop_div(a: int, b: int):
    assume(b != 0)
    assert a // b * b + a % b == a

@requires(lambda price: price >= 0)
@ensures(lambda result, price: 0 <= result <= price)
def discount(price: int, percent: Percent) -> int:
    return price - price * percent // 100 - (1 if percent == 100 else 0)

@ensures(lambda result, xs: result in xs)
def biggest(xs: Annotated[list[int], Len(1)]) -> int:
    best = 0
    for x in xs:
        if x > best:
            best = x
    return best

@dataclass
class Item:
    name: Annotated[str, Len(1, 5)]
    qty: Annotated[int, Between(1, 9)]
    tag: Optional[Literal['a', 'b']] = None

def prop_items(items: list[Item], lookup: dict[str, int], pair: tuple[int, str]):
    assert len({i.name for i in items}) == len(items)

@dataclass
class Tree:
    value: int
    left: 'Tree | None' = None
    right: 'Tree | None' = None

def depth(t):
    return 0 if t is None else 1 + max(depth(t.left), depth(t.right))

def prop_tree(t: Tree):
    assert depth(t) < 4

class Color(Enum):
    RED = 1
    BLUE = 2

def prop_enum(a: Color, b: Color, c: bool):
    pass

def test_unit():
    assert days(2, True) == 29

def test_broken():
    print('some text')
    assert days(2, True) == 30

class Airlock(Model):
    def init(self): return (False, False)
    def actions(self, s): return ['inner', 'outer']
    def step(self, s, a):
        inner, outer = s
        if a == 'inner':
            return None if outer else (not inner, outer)
        return (inner, not outer)
    def check(self, s): return not (s[0] and s[1])

class Rivers(Model):
    """The farmer, the wolf, the goat and the cabbage."""
    def init(self): return (0, 0, 0, 0)
    def actions(self, s): return range(4)
    def step(self, s, a):
        if s[a] != s[0]: return None
        t = list(s); t[0] = 1 - t[0]
        if a: t[a] = t[0]
        f, w, g, c = t
        if (w == g != f) or (g == c != f): return None
        return tuple(t)
    def goal(self, s): return s == (1, 1, 1, 1)

class Two(Model):
    """Two locks, taken in different orders."""
    def init(self): return ((), ())
    def actions(self, s): return [0, 1]
    def step(self, s, who):
        want = [('a', 'b'), ('b', 'a')][who]
        have = s[who]
        if len(have) == 2:
            new = ('x',) * 3
        elif len(have) == 3: return None
        else:
            lock = want[len(have)]
            if lock in s[1 - who] and len(s[1 - who]) < 3: return None
            new = have + (lock,)
        return (new, s[1]) if who == 0 else (s[0], new)
    def done(self, s): return all(len(x) == 3 for x in s)


def show(report):
    import re
    return re.sub(r'\w+\.py:', 'file:', str(report))


for report in verify(seed=3):
    print(show(report), report.replay or '')
print(show(check(prop_bad_sum, replay='1.5j.0')))
print(check(prop_days, runs=10, cases=5).json())


def prop_limits(a: Annotated[int, range(0, 50, 7)], b: Annotated[float, Between(0.5, 0.75)], c: Annotated[int, lambda n: n % 3 == 1],
                d: Annotated[set[int], Len(2, 4)], e: Annotated[bytes, Len(3, 3)], f: Annotated[int, Between(None, -4)]):
    assert a % 7 == 0 and 0.5 <= b <= 0.75 and c % 3 == 1 and 2 <= len(d) <= 4 and len(e) == 3 and f <= -4


print(check(prop_limits))
for wrong in (lambda x: 1, 5):
    try:
        print(check(wrong))
    except TypeError as error:
        print('TypeError', error)


def prop_kind(f: 'open'):
    pass


print(check(prop_kind))


@requires(lambda n: n >= 0, 'n is not negative')
def root(n: int) -> int:
    return int(n ** 0.5)


try:
    root(-1)
except AssertionError as error:
    print(type(error).__name__, error)
