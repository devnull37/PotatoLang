"""A small price list."""
import os
from typing import Annotated

type Percent = Annotated[int, range(0, 101)]


def discount(price: int, percent: int) -> int:
    if percent >= 50:
        percent = 50
    return price - price * percent // 100


def spin(n):
    while n != 3:
        n = n + 1 if n < 3 else n
    return n


def leak(n):
    if n > 5:
        os.listdir('/')
    return n


def prop_discount(price: Annotated[int, range(0, 100000)], percent: Percent):
    assert 0 <= discount(price, percent) <= price


def test_discount():
    assert discount(200, 10) == 180
