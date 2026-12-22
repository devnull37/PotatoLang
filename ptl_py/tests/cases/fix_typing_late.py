import typing
from typing import List, Dict, Callable, Iterable, Optional, OrderedDict, Counter, ChainMap, Deque, get_origin, get_args
import collections, collections.abc
print(List[int], Dict[str, int], Callable[[int], str], Iterable[int], Optional[Callable[..., int]], OrderedDict[str, int], Counter[str], ChainMap[str, int], Deque[int])
print(get_origin(Callable[[int], str]) is collections.abc.Callable, get_args(Callable[[int], str]), get_origin(typing.Mapping[str, int]) is collections.abc.Mapping)
print(typing.Sequence is typing.Sequence, typing.Sequence, isinstance([], typing.Sequence), isinstance({}, typing.Mapping), isinstance(5, typing.Hashable))
try: typing.Nope
except AttributeError as e: print(e)
try:
    from typing import Nope
except ImportError as e: print(str(e).split(" (")[0])
print(all(n in dir(typing) for n in ("List", "Callable", "cast")), sorted(dir(typing)) == dir(typing), hasattr(typing, "Awaitable"), hasattr(typing, "Zzz"))
from typing import *
print(Awaitable[int], AsyncIterator[int], Generator[int, None, str], Pattern[str], Match[str], Type[int], Tuple[int, ...], ContextManager[int], Text is str)
print([n for n in typing.__all__ if not hasattr(typing, n)])
class P(Mapping[str, int]):
    def __getitem__(self, k): return 1
    def __iter__(self): return iter("ab")
    def __len__(self): return 2
print(dict(P()), "a" in P(), P().get("q"), P.__mro__[1:3])
def f(cb: Callable[[int], int], xs: Iterable[int] = ()) -> Iterator[int]: return map(cb, xs)
print(typing.get_type_hints(f))
from collections import ChainMap as CM, UserDict, UserList, UserString, Counter as C, namedtuple, OrderedDict as OD
print(CM({"a": 1}, {"a": 2, "b": 3})["b"], UserDict(a=1), UserList([1]) + [2], UserString("ab") * 2, C("aab"), OD(a=1), namedtuple("N", "x y")(1, 2))
from typing import NoDefault, ParamSpec, TypeVar, Protocol, get_protocol_members, is_protocol, get_overloads, overload, clear_overloads, SupportsBytes, SupportsComplex
P1 = ParamSpec("P1"); T1 = TypeVar("T1"); T2 = TypeVar("T2", default=int)
print(P1.args, P1.kwargs, P1.args == P1.args, P1.args == P1.kwargs, P1.args.__origin__ is P1, NoDefault, T1.__default__, T1.has_default(), T2.__default__, T2.has_default())
class Pr(Protocol):
    a: int
    def f(self): ...
print(sorted(get_protocol_members(Pr)), is_protocol(Pr), is_protocol(int))
try: get_protocol_members(int)
except TypeError as e: print(e)
@overload
def ov(x: int) -> int: ...
@overload
def ov(x: str) -> str: ...
def ov(x): return x
print(len(get_overloads(ov)), ov(3)); clear_overloads(); print(get_overloads(ov))
print(isinstance(1j, SupportsComplex), isinstance(b"", SupportsBytes), isinstance(1, SupportsBytes))
