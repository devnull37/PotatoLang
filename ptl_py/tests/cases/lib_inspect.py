import inspect
import functools
import typing
import collections
import dataclasses
from inspect import signature, Parameter, Signature
def f(a, b:int=1, /, c=2, *args, d, e:str='x', **kw) -> str: pass
s = inspect.signature(f)
for p in s.parameters.values(): print(p, p.kind, repr(p), p.kind.name, repr(p.kind), p.kind.description)
print(s, repr(s), s.parameters)
for args, kw in [((), {}), ((1,2,3,4,5), {'d':1}), ((1,), {}), ((1,), {'d':2,'a':3}), ((1,), {'c':1,'d':2,'z':1})]:
    try:
        ba = s.bind(*args, **kw); print(ba, ba.args, ba.kwargs); ba.apply_defaults(); print(ba.arguments)
    except TypeError as e: print(e)
def g(x, y): pass
for args, kw in [((1,2,3), {}), ((1,), {'x':2}), ((1,2), {'z':1})]:
    try: inspect.signature(g).bind(*args, **kw)
    except TypeError as e: print(e)
def k(*, q): pass
for args, kw in [((), {}), ((1,), {})]:
    try: inspect.signature(k).bind(*args, **kw)
    except TypeError as e: print(e)
print(inspect.signature(functools.partial(f, 1, 2, 3, d=4)))
print(inspect.signature(functools.partial(g, x=4)))
class C:
    def __init__(self, a, b=2): pass
    def m(self, z): pass
    def __call__(self, w): pass
print(inspect.signature(C), inspect.signature(C(1).m), inspect.signature(C.m), inspect.signature(C(1)))
NT = collections.namedtuple('NT','a b', defaults=[1])
print(inspect.signature(NT))
class E: pass
print(inspect.signature(E))
def h(a: typing.Optional[int] = None, b: list[int] = [], c: C = None, d: 'x' = 1) -> None: pass
print(inspect.signature(h))
import dataclasses
@dataclasses.dataclass
class D:
    x: int
    y: str = 'a'
    z: list = dataclasses.field(default_factory=list)
    w: int = dataclasses.field(default=0, kw_only=True)
print(inspect.signature(D))
try: inspect.signature(5)
except TypeError as e: print(e)
spec = inspect.getfullargspec(f)
print(spec)
print(inspect.formatannotation(int), inspect.formatannotation(C), inspect.formatannotation(typing.Any))


def p(fn):
    try:
        print(repr(fn()))
    except BaseException as e:
        print('!', type(e).__name__, e)


def gen():
    yield 1


async def co():
    pass


async def ag():
    yield 1


class Doc:
    """  Class doc.

        Indented.
    """

    def method(self):
        """Method doc."""

    @property
    def prop(self):
        return 1

    @staticmethod
    def st():
        pass

    @classmethod
    def cm(cls):
        pass


class Sub(Doc):
    def method(self):
        pass


for fn in [gen, co, ag, f, Doc().method]:
    print(inspect.isgeneratorfunction(fn), inspect.iscoroutinefunction(fn), inspect.isasyncgenfunction(fn))
c = co()
g1 = gen()
print(inspect.iscoroutine(c), inspect.isawaitable(c), inspect.isgenerator(g1), inspect.isawaitable(g1))
c.close()
print(inspect.isfunction(f), inspect.isfunction(Doc.method), inspect.isfunction(len), inspect.isbuiltin(len),
      inspect.ismethod(Doc().method), inspect.ismethod(Doc.method), inspect.ismethod(Doc.cm), inspect.isclass(Doc),
      inspect.isclass(Doc()), inspect.ismodule(inspect), inspect.isroutine(len), inspect.isroutine(Doc))
print(repr(inspect.getdoc(Doc)))
print(repr(inspect.getdoc(Doc.method)))
print(repr(inspect.getdoc(Sub().method)))
print(repr(inspect.cleandoc('\n    first\n\n      second\n    third\n\n')))
print([n for n, v in inspect.getmembers(Doc) if not n.startswith('__')])
print([n for n, v in inspect.getmembers(Doc(), inspect.ismethod) if not n.startswith('__')])
print([n for n, v in inspect.getmembers(Sub, predicate=inspect.isfunction) if not n.startswith('__')])
print([k.__name__ for k in inspect.getmro(Sub)])


def deco(fn):
    @functools.wraps(fn)
    def wrapper(*args, **kwargs):
        return fn(*args, **kwargs)
    return wrapper


@deco
def wrapped(a, b=2):
    pass


print(signature(wrapped), signature(wrapped, follow_wrapped=False), inspect.unwrap(wrapped).__name__)
s = Signature([Parameter('a', Parameter.POSITIONAL_ONLY), Parameter('b', Parameter.KEYWORD_ONLY, default=1, annotation=int)],
              return_annotation=str)
print(s, s.parameters['b'].default, s.parameters['a'].default is Parameter.empty, s.return_annotation)
print(s.replace(return_annotation=Signature.empty))
p(lambda: Parameter('a', Parameter.VAR_POSITIONAL, default=1))
p(lambda: Signature([Parameter('a', Parameter.KEYWORD_ONLY), Parameter('b', Parameter.POSITIONAL_ONLY)]))
w = lambda x, *y, **z: 0
print(signature(w))
for name, par in signature(f).parameters.items():
    if par.default is not par.empty:
        print(name, par.default)
p(lambda: inspect.currentframe() is None or True)
