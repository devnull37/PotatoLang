# `isinstance` believes a `__class__` that a class defines (proxies, mocks)
import functools
from collections.abc import Sized


class Proxy:
    def __init__(self, value):
        self.value = value

    @property
    def __class__(self):
        return type(self.value)

    def __index__(self):
        return self.value

    def __eq__(self, other):
        return self.value == other

    def __hash__(self):
        return hash(self.value)


class Base:
    pass


class Child(Base):
    pass


class Odd:
    __class__ = 5


class Fails:
    @property
    def __class__(self):
        raise ValueError('no class')


class Meta(type):
    def __instancecheck__(cls, value):
        return value == 1

    def __subclasscheck__(cls, value):
        return value is int


class Asked(metaclass=Meta):
    pass


p, q = Proxy(3), Proxy(Child())
print(isinstance(p, int), isinstance(p, bool), isinstance(p, (str, int)), isinstance(p, int | str), isinstance(p, Proxy))
print(isinstance(q, Base), isinstance(q, Child), isinstance(q, (int, str)), isinstance(p, object), type(p) is Proxy)
print(isinstance(Proxy([1]), Sized), isinstance(Proxy(1), Sized), isinstance(Proxy(True), int), issubclass(p.__class__, int))
print(isinstance(Odd(), int), isinstance(Odd(), Odd))
print(isinstance(Fails(), Fails))
try:
    print(isinstance(Fails(), int))
except ValueError as error:
    print('ValueError', error)
print(isinstance(Proxy(1), Asked), isinstance(Proxy(2), Asked))


def kind(x):
    match x:
        case bool():
            return 'bool'
        case int(n):
            return 'int', type(n).__name__
        case str():
            return 'str'
        case Base():
            return 'base'
    return 'other'


print([kind(x) for x in (p, q, Proxy(True), Proxy('a'), Proxy(2.5), 4, Child())])


@functools.singledispatch
def named(x):
    return 'any'


@named.register
def _(x: int):
    return 'int'


print(named(p), named(q))


def many(values):
    found = 0
    for value in values:
        if isinstance(value, int):
            found += 1
        if isinstance(value, Base):
            found += 100
    return found


print(many([p, q, 1, 'a', Child(), Base()] * 400), many([1, 2, 'a', None] * 400))
