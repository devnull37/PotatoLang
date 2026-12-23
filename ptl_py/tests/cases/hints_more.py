import asyncio
import contextlib
import dataclasses
import functools
import os
import types
from collections.abc import AsyncIterator, Callable, Generator, Iterable, Iterator, Mapping, Sequence, Set
from dataclasses import dataclass
from datetime import timedelta
from typing import (Annotated, ClassVar, NotRequired, ReadOnly, Required, TypedDict, get_args, get_origin,
                    get_type_hints, no_type_check)


def attempt(f, *args):
    try: print(f(*args))
    except Exception as e: print(type(e).__name__, e)


# ---- names of the class body and of the functions around
class Outer:
    class Inner: pass
    y: 'Inner'
    Al = int
    def m(self, q: Al, r: 'int' = 1) -> list[Al]: return q
class Under(Outer): z: 'int'
class En: int = str; x: 'int'
class Ga:
    A = 'shadow'
    x: 'A'
class A: pass


for f in (Outer, Under, En): attempt(get_type_hints, f)
attempt(get_type_hints, Ga)
attempt(get_type_hints, Ga, globals())
print(Outer.m.__annotations__)


def main(limit):
    class L: pass
    def deco(f): return f
    def f(a: L, b: Annotated[int, lambda n: n < limit]): pass
    @deco
    def g(a: L | None = None) -> L: pass
    print(f.__annotations__['a'], f.__annotations__['b'].__metadata__[0](limit - 1), g.__annotations__)
    class C:
        x: L
        def date(self) -> date: return 1
    print(C.x if hasattr(C, 'x') else C.__annotations__)


try: main(5)
except NameError as e: print(e)


# ---- where a function finds its names
@dataclass
class Node:
    next: 'Node | None' = None
    n: int = 0
print(get_type_hints(Node.__init__), Node.__init__.__module__)
ns = {}
exec("class Q: pass\ndef qf(a: 'Q'): pass", ns)
print(list(get_type_hints(ns['qf'])))
def f1(a: 'A'): pass
f1.__module__ = None
attempt(get_type_hints, f1)
@no_type_check
def f2(a: 'Nope'): pass
attempt(get_type_hints, f2)
def f3(c: list['A'] | None, d: list['A'] | dict['str', 'A']): pass
attempt(get_type_hints, f3)
def f4(a: list[Annotated[int, 1]], c: dict[str, list[Annotated[int, 1]]], d: int | Annotated[str, 2]): pass
attempt(get_type_hints, f4)
class T(TypedDict): a: Required[int]; b: NotRequired[Annotated[int, 1]]; c: ReadOnly[int]
attempt(get_type_hints, T)
for text in ('a b', ' int', 'list[int', '(int, str)', 'ClassVar[int]'):
    def h(): pass
    h.__annotations__ = {'a': text}
    attempt(get_type_hints, h)
attempt(get_type_hints, types.ModuleType('mo'))
attempt(get_type_hints, 5)
try: get_type_hints(functools.partial(f1, 1))
except TypeError as e: print('partial')


# ---- the classes of collections.abc take types
def g1(a: Sequence[int], b: 'Iterator[A]', c: Callable[[int, str], bool], d: Mapping[str, 'A'], e: Callable[..., int]) -> Iterable[int]: pass
print(get_type_hints(g1))
for tp in (Sequence[int], Callable[[int, str], bool], Callable[..., int], Callable[[], None], Mapping[str, int], Generator[int, None, None],
           AsyncIterator[int], Set[int], contextlib.AbstractContextManager[int], functools.partial[int], types.MappingProxyType[str, int]):
    print(tp, get_origin(tp).__name__, get_args(tp), tp == eval(str(tp).replace('collections.abc.', '').replace('mappingproxy', 'types.MappingProxyType').replace('NoneType', 'None')))
print(os.PathLike[str], dataclasses.Field[int])
class MySeq(Sequence[int]):
    def __getitem__(self, i): return [1, 2][i]
    def __len__(self): return 2
print(list(MySeq()), MySeq.__orig_bases__, isinstance(MySeq(), Sequence))
attempt(lambda: Callable[int])
from collections.abc import Hashable, Sized
attempt(lambda: Sized[int])
attempt(lambda: Hashable[int])


@functools.singledispatch
def sd(x): return 'object'
@sd.register
def _(x: 'str | list'): return 'sl'
@sd.register
def _(x: 'A'): return 'A'
print(sd('a'), sd([]), sd(A()), sd(1))
for kind in (int, object):
    try: timedelta.__new__(kind, 1)
    except TypeError as e: print(e)


# ---- callbacks and tasks keep their order
async def order():
    log = []
    async def step(name, n):
        for i in range(n): log.append((name, i)); await asyncio.sleep(0)
    loop = asyncio.get_running_loop()
    t = asyncio.create_task(step('a', 2))
    t.add_done_callback(lambda t: log.append('done'))
    loop.call_soon(log.append, 'cb')
    u = asyncio.create_task(step('b', 3))
    loop.call_soon(log.append, 'cb2')
    await t
    assert 'done' in log
    await u
    print(log)
asyncio.run(order())
