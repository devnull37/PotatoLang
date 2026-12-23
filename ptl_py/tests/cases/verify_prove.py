# `prove`: every input, a real input that fails, or the reason why there is no proof
import re
import sys
import types

from ptl_verify import prove

SOURCE = '''from collections import Counter
from dataclasses import dataclass
from enum import Enum
from functools import reduce
from typing import Annotated, Literal

from ptl_verify import Between, Len, Where, assume, ensures, requires

Natural = Annotated[int, Between(0, None)]
Small = Annotated[int, Between(-3, 3)]


def middle(a, b):
    return (a + b) // 2


def prop_middle(a: int, b: int):
    assume(a <= b)
    assert a <= middle(a, b) <= b


def prop_big(n: int):
    assert n + 5 != 1234567890123


def prop_divide(a: int, b: int):
    if b == 0:
        try:
            a // b
        except ZeroDivisionError as error:
            return
        assert False
    q, r = divmod(a, b)
    assert q * b + r == a and (0 <= r < b or b < r <= 0)


def gcd(a, b):
    while b:
        assert a >= 0 and b >= 0
        a, b = b, a % b
    return a


def prop_gcd(a: Natural, b: Natural):
    assert gcd(a, b) >= 0


def find(values, x):
    low, high = 0, len(values)
    while low < high:
        at = (low + high) // 2
        if values[at] < x:
            low = at + 1
        else:
            high = at
    return low


def prop_find(values: Annotated[list[int], Len(0, 3)], x: int):
    values.sort()
    at = find(values, x)
    assert all([v < x for v in values[:at]]) and all([v >= x for v in values[at:]])


def prop_find_wrong(values: Annotated[list[int], Len(0, 3)], x: int):
    at = find(values, x)
    assert all([v < x for v in values[:at]])


class Side(Enum):
    LEFT = -1
    RIGHT = 1


@dataclass
class Point:
    x: int
    y: int

    def move(self, side: Side, steps: int):
        return Point(self.x + side.value * steps, self.y)


def prop_move(p: Point, side: Side, steps: int):
    back = Side.LEFT if side is Side.RIGHT else Side.RIGHT
    assert p.move(side, steps).move(back, steps) == p


def prop_kinds(x: int | None | Literal['a']):
    match x:
        case None:
            assert not x
        case 'a':
            assert x == 'a'
        case int(n) if n > 3:
            assert n >= 4
        case int():
            assert isinstance(x, int) and type(x) is int and x <= 3


@requires(lambda items: all([x > 0 for x in items]))
@ensures(lambda result, items: result >= len(items))
def add_up(items: Annotated[list[int], Len(0, 4)]) -> int:
    return reduce(lambda a, b: a + b, items, 0)


calls = 0


def prop_state(n: int):
    global calls
    calls += 1
    assert calls == 1                   # each way starts with a fresh module


def prop_square(n: int):
    assert n * n % 4 in (0, 1) and n * (n + 1) % 2 == 0


def prop_filter(n: Annotated[int, Where(lambda n: n % 5 == 0)]):
    assert n % 10 in (0, 5)


def prop_steps(n: Annotated[int, Between(1, None)]):
    while n != 1:
        assert n >= 1
        n = n // 2 if n % 2 == 0 else 3 * n + 1
    assert n == 1


def prop_lists(values: list[int]):
    assert sum(values) == sum(values[::-1])


def prop_nested(values: list[list[Small]]):
    assert sum([len(v) for v in values]) >= 0


def total(n):
    s = 0
    for i in range(n):
        assert s >= i
        s += i + 1
    return s


def prop_weak(n: Natural):
    assert total(n) * 2 == n * (n + 1)


def untrue(n):
    i = 0
    while i < n:
        assert i < 5
        i += 1
    return i


def prop_untrue(n: Annotated[int, Between(0, 1000)]):
    untrue(n)


def prop_changes(n: Natural):
    seen = []
    i = 0
    while i < n:
        assert i >= 0
        seen += [i]
        i += 1
    assert len(seen) == n


def prop_float(n: int):
    assert n / 2 <= abs(n)


def prop_text(n: int):
    assert int(str(n)) == n


def prop_xor(n: int):
    assert n ^ n == 0


def prop_count(values: Annotated[list[Small], Len(0, 2)]):
    assert sum(Counter(values).values()) == len(values)


def prop_same(a: int, b: int):
    assert a is not b or a == b


def prop_random(n: int):
    import random
    assert random.random() < n or True


def prop_wrong_type(n: int):
    try:
        n + 'a'
    except TypeError:
        return
    assert False


def prop_words(s: str):
    assert s == s
'''

shop = sys.modules['shop'] = types.ModuleType('shop')
exec(compile(SOURCE, 'shop.py', 'exec'), shop.__dict__)


def read(name):
    return SOURCE if name == 'shop' else None


for name, value in list(vars(shop).items()):
    if name.startswith('prop_') or name == 'add_up':
        print(re.sub(r'\w+\.py:', 'line ', str(prove(value, read=read))))
assert not prove(shop.prop_float, read=read) and prove(shop.prop_middle, read=read)
