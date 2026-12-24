"""Tests where a wrong answer is easy: a limit ends the search, or the test does not run."""
from functools import partial
from typing import Annotated

from helper import slow
from ptl_verify import Between, assume


def burn(count):
    total = 0
    for i in range(count):
        total += i
    return total


def prop_last(n: Annotated[int, range(0, 10)]):
    burn(2_500_000 if n == 4 else 900_000)
    assert n != 4


def prop_none(n: int):
    burn(50_000)
    assume(False)
    assert False


def test_memory():
    assert len(bytearray(40_000_000))


@slow
def test_wrapped():
    assert False


def is_true(x):
    assert x


test_part = partial(is_true, 0)


def test_gen():
    yield 1
    assert False


def prop_big(n: Annotated[int, Between(0, 2 ** 256 - 1)]):
    assert n < 2 ** 200


def prop_idle(n: int):
    burn(300_000)
