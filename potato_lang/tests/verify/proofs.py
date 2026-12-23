from dataclasses import dataclass
from typing import Annotated

from ptl_verify import Between, Len, assume, ensures, requires


def clamp(x, low, high):
    return max(low, min(x, high))


def prop_clamp(x: int, low: int, high: int):
    assume(low <= high)
    assert low <= clamp(x, low, high) <= high


def prop_rare(n: int):
    assert n * 7 != 86419753


def total(n):
    s = 0
    for i in range(1, n + 1):
        assert 2 * s == i * (i - 1) and i >= 1
        s += i
    return s


def prop_total(n: Annotated[int, Between(0, 20_000)]):
    assert 2 * total(n) == n * (n + 1)


def root(n):
    x = 0
    while (x + 1) * (x + 1) <= n:
        assert x >= 0 and x * x <= n
        x += 1
    return x


@requires(lambda n: 0 <= n <= 1_000_000)
@ensures(lambda result, n: result * result <= n < (result + 1) * (result + 1))
def square_root(n: Annotated[int, Between(-5, 2_000_000)]) -> int:
    return root(n)


@dataclass(frozen=True)
class Money:
    cents: int

    def share(self, people):
        each, rest = divmod(self.cents, people)
        return [Money(each + (at < rest)) for at in range(people)]


def prop_share(money: Money, people: Annotated[int, Between(1, 6)]):
    parts = money.share(people)
    assert sum([part.cents for part in parts]) == money.cents
    assert max(parts, key=lambda p: p.cents).cents - min(parts, key=lambda p: p.cents).cents <= 1


def prop_sorted(values: list[int]):
    assert sorted(values)[::-1] == sorted(values, reverse=True)


def prop_three(values: Annotated[list[int], Len(0, 3)]):
    assert sum(sorted(values)) == sum(values)


def prop_half(n: int):
    assert abs(n / 2) <= abs(n)


def prop_collatz(n: Annotated[int, Between(1, None)]):
    while n != 1:
        assert n >= 1
        n = n // 2 if n % 2 == 0 else 3 * n + 1
    assert n == 1


def test_one():
    assert clamp(5, 0, 3) == 3
