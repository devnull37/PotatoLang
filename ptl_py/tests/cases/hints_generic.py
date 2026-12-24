"""Generic types, annotations that are evaluated early, and what reads them."""
import array, asyncio, collections.abc as c, concurrent.futures, contextlib, contextvars, functools, graphlib
import inspect, logging, subprocess, typing, weakref
from functools import singledispatch
from typing import *

P = ParamSpec('P')
R = TypeVar('R')
T = TypeVar('T')
K = TypeVar('K')
Ts = TypeVarTuple('Ts')


def fails(call):
    try:
        print('no error', call())
    except Exception as e:
        print(type(e).__name__, e)


class Svc:
    class Ctx:
        user = 'u'

    @staticmethod
    def inject(fn: Callable[Concatenate[Ctx, P], R]) -> Callable[P, R]:
        def w(*a, **k):
            return fn(Svc.Ctx(), *a, **k)
        return w


@Svc.inject
def f(ctx, x):
    return ctx.user, x


print(f(3), Concatenate[int, P], Callable[Concatenate[int, P], R], c.Callable[Concatenate[int, P], R])
print(get_args(c.Callable[P, R]), get_args(c.Callable[Concatenate[int, P], R]), get_args(Callable[[int, str], None]))
print(c.Callable[P, R], c.Callable[[P], R] == c.Callable[P, R], c.Callable[..., R][int], Callable[P, R].__parameters__)
fails(lambda: Concatenate[int, str])


class Table:
    Row = tuple

    def dump(self, rows: list[Row], out: typing.IO[str]) -> None: ...
    def a(self, x: Row, r: weakref.ref[Row], g: ExceptionGroup[ValueError], h: BaseExceptionGroup[ValueError]): ...
    def b(self, x: Row, r: concurrent.futures.Future[Row], q: functools.cached_property[int]): ...
    def d(self, x: Row, n: contextlib.nullcontext[int], t: contextvars.Token[int], p: subprocess.Popen[bytes]): ...
    def e(self, x: Row, n: logging.LoggerAdapter[int], s: logging.StreamHandler[int], t: graphlib.TopologicalSorter[str]): ...
    def g(self, x: Row, a: array.array[int], m: c.MappingView[int], y: subprocess.CompletedProcess[str]): ...


print(IO[str], sorted(Table.e.__annotations__))
fails(lambda: ValueError[int])
fails(lambda: c.Hashable[int])


# type parameters in a class
class Repo:
    U = 'mine'

    class Page[T]:
        items: list[T]

        def __init__(self, items: list[T]) -> None:
            self.items = items

        def kind(self):
            return T

    def f[T](self, x: T) -> list[T]:
        return [T, x]

    def g[U](self, x: U):
        return U, self.U

    def outer[A](self):
        def inner(x: A):
            return A
        return inner


print(Repo.Page([1]).items, Repo.Page([1]).kind(), Repo().f(1), Repo().g(2), Repo().outer()(1))
print(Repo.Page[int], Repo.Page.__type_params__, Repo.Page.__parameters__, 'T' in vars(Repo), Repo().f.__annotations__)


# annotations that name something with more than one value
fs = []
for X in (int, str):
    def conv(x: X) -> X:
        return X(x)
    fs.append(conv)
print([g.__annotations__ for g in fs])
Y = int


def g(a: Y): ...


Y = str


def h(a: Y, b: 'Y' = 1): ...


del Y
print(g.__annotations__, h.__annotations__)


# the alias with a value for its variable
Pair = dict[str, list[T]]
print(Pair[int], Pair.__parameters__, tuple[T, T][int], c.Mapping[str, T][int], c.Callable[[T], None][int])
print((list[T] | None)[int], (list[T] | None).__parameters__, Optional[list[T]][int], Dict[str, list[T]][int])
print(dict[K, T][int, str], dict[K, T].__parameters__, list[List[T]][int], list[list[T] | K].__parameters__)
print(tuple[int, Unpack[Ts]][str, bytes], tuple[Unpack[Ts]][()], c.Callable[P, T][[int, str], bool], c.Callable[P, None][int, str])
fails(lambda: list[int][str])
fails(lambda: dict[K, T][int])
fails(lambda: list[T][int, str])
fails(lambda: (int | None)[str])


def hinted(x: Pair[int], y: Pair): ...


print(get_type_hints(hinted))


# the parameters of classes
class G(Generic[T]): ...
class Pr(Protocol[T]): ...
class D(Dict[K, list[T]]): ...
class E(G[int]): ...
class F(G[T], Generic[K, T]): ...
class N[A, B]: ...
class M(N[int, str]): ...


print(G.__parameters__, Pr.__parameters__, D.__parameters__, E.__parameters__, F.__parameters__, N.__parameters__)
print(D.__mro__[1:], D[str, int], D(a=1), isinstance(D(), dict), G[int].__parameters__)


@singledispatch
def s(o):
    return 'any'


@s.register
def _(o: Union[int, str]):
    return 'int or str'


@s.register
def _(o: Optional[bytes]):
    return 'bytes or None'


@s.register(Union[float, list])
def _(o):
    return 'float or list'


print(s(1), s(b''), s(None), s(1.5), s({}))
fails(lambda: s.register(Union[int, 'x'], lambda o: 1) and None)


class Named:
    name = __qualname__
    mod = __module__
    log = logging.getLogger(__qualname__).name

    class In:
        name = __qualname__

    def f(self):
        return __name__


print(Named.name, Named.mod, Named.log, Named.In.name, Named.__qualname__)


def tool(name: 'str', n: 'int' = 3) -> 'list[bool]': ...
class Item:
    size: 'int'
    other: 'Item'


print(inspect.get_annotations(tool, eval_str=True), inspect.get_annotations(tool))
print(inspect.signature(tool, eval_str=True), inspect.signature(tool))
print(inspect.signature(functools.partial(tool, 'x'), eval_str=True), inspect.get_annotations(Item, eval_str=True))
print(inspect.Signature.from_callable(tool, eval_str=True).parameters['n'].annotation)
print(inspect.get_annotations(tool, eval_str=True, locals={'str': 5}))
fails(lambda: inspect.get_annotations(3))


async def main():
    t = asyncio.create_task(asyncio.sleep(1))
    await asyncio.sleep(0)
    t.cancel('shutdown')
    try:
        await t
    except asyncio.CancelledError as e:
        print(repr(e), t.cancelled())

    async def two():
        try:
            await asyncio.sleep(1)
        except asyncio.CancelledError as e:
            print('inside', repr(e))
            raise
    t = asyncio.create_task(two())
    await asyncio.sleep(0)
    t.cancel()
    print(await asyncio.gather(t, return_exceptions=True))

asyncio.run(main())
