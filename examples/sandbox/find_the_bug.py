# Find the bug: `check` makes inputs from the annotations and shows the smallest one that fails
from typing import Annotated
from ptl_verify import check


def split_bill(cents: int, people: int) -> list[int]:
    share = cents // people
    return [share] * people          # who pays the rest?


def prop_split(cents: Annotated[int, range(0, 100_000)], people: Annotated[int, range(1, 10)]):
    shares = split_bill(cents, people)
    assert len(shares) == people
    assert sum(shares) == cents


print(check(prop_split))


def split_fair(cents: int, people: int) -> list[int]:
    share, rest = divmod(cents, people)
    return [share + (i < rest) for i in range(people)]


def prop_fair(cents: Annotated[int, range(0, 100_000)], people: Annotated[int, range(1, 10)]):
    shares = split_fair(cents, people)
    assert len(shares) == people and sum(shares) == cents and max(shares) - min(shares) <= 1


print(check(prop_fair))
