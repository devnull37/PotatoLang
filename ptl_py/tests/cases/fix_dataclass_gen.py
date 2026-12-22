# the methods a dataclass generates, and attribute hooks on the fast paths
from dataclasses import dataclass, field, fields, InitVar, KW_ONLY, FrozenInstanceError, replace, asdict
from typing import ClassVar
import inspect


def tried(f, *a, **k):
    try:
        return f(*a, **k)
    except Exception as e:
        return f'{type(e).__name__}: {e}'


@dataclass
class P:
    x: int
    y: int = 2
    tags: list = field(default_factory=list)
    hidden: str = field(default='h', repr=False, compare=False)
    n: ClassVar[int] = 5


print(P(1), P(1) == P(1), P(1) == P(2), P(1) == 3, P(1).tags is P(1).tags)
print(tried(P), tried(P, 1, 2, [], 'q', 9), tried(P, 1, x=2), tried(P, 1, zz=2))
print(inspect.signature(P), P.__init__.__qualname__, P.__init__.__annotations__)
print(P.__repr__.__qualname__, P.__eq__.__name__, P.__hash__, P.__match_args__)


@dataclass(order=True, frozen=True)
class F:
    a: int
    b: str = 'b'


print(F(1) < F(2), F(1) <= F(1), F(3) > F(2), F(1, 'z') >= F(1, 'y'), sorted([F(3), F(1), F(2)]))
print(hash(F(1)) == hash(F(1)), len({F(1), F(1), F(2)}), tried(lambda: F(1) < 3))
print(tried(setattr, F(1), 'a', 2), tried(delattr, F(1), 'a'), F.__hash__.__qualname__)


@dataclass
class K:
    a: int
    _: KW_ONLY
    b: int = 3
    c: InitVar[int] = 4
    d: int = field(init=False)
    e: list = field(init=False, default_factory=lambda: [1])

    def __post_init__(self, c):
        self.d = self.a + self.b + c


print(K(1), K(1, b=5, c=6), tried(K, 1, 2), tried(K), inspect.signature(K.__init__))


@dataclass
class S:
    self: int
    other: int = 1


@dataclass
class Empty:
    pass


@dataclass
class Tree:
    kids: list


t = Tree([])
t.kids.append(t)
print(S(3), Empty(), Empty() == Empty(), t, asdict(P(4)), replace(F(1), b='c'))


@dataclass
class Own:
    a: int

    def __repr__(self):
        return 'own'

    def __eq__(self, other):
        return True


class Sub(P):
    pass


print(Own(1), Own(1) == Own(2), Sub(1), Sub(1) == P(1), [f.name for f in fields(Sub)])


class Hook:
    x = 1

    def __init__(self):
        self.y = 2

    def __getattribute__(self, name):
        return 'got ' + name if not name.startswith('__') and name != 'call' else object.__getattribute__(self, name)

    def call(self):
        return self.y


h = Hook()
for i in range(3):
    print(h.x, h.y, h.call())


class Meth:
    def f(self):
        return 'f'

    def __getattribute__(self, name):
        if name == 'f':
            return lambda: 'other f'
        return super().__getattribute__(name)


m = Meth()
for i in range(3):
    print(m.f())


class Prop:
    def __init__(self):
        self.a = 1
        self.__dict__['b'] = 'own'

    @property
    def b(self):
        return self.a * 10

    @property
    def bad(self):
        return self.missing

    @property
    def gen(self):
        yield from range(self.a + 2)

    @b.setter
    def b(self, v):
        self.a = v


class Prop2(Prop):
    b = 7


p = Prop()
for i in range(3):
    p.b = i + p.b
    print(p.a, p.b, list(p.gen)[:3], tried(lambda: p.bad))
q = Prop2()
print(q.b, q.a)
q.b = 3
print(q.b, q.a)


class Late:
    @property
    def v(self):
        return 'property'


o = Late()
print(o.v)
Late.v = 'plain'
print(o.v)
o.v = 'mine'
print(o.v)
Late.v = property(lambda self: 'again')
print(o.v)
