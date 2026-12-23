"""Tests that use much of their budget."""
import asyncio
import functools


def work(count):
    total = 0
    for i in range(count):
        total += i % 7
    return total


def prop_slow(n: int):
    work(100_000)


def prop_late(xs: list[int]):
    work(30_000)
    assert len(xs) < 9


def plain(func):
    @functools.wraps(func)
    def inner(*args):
        return func(*args)
    return inner


@plain
async def test_wrapped():
    await asyncio.sleep(0)
    assert False


async def spin(count):
    for _ in range(count):
        await asyncio.sleep(0)


async def test_orders():
    await asyncio.gather(spin(6), spin(6))
