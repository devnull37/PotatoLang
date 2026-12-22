# which checks isinstance() and issubclass() ask, and in which order
from abc import ABC, ABCMeta, abstractmethod
from collections.abc import Iterable, Sized, Mapping
from enum import Enum, IntEnum
class Loud(type):
    def __instancecheck__(cls, o): print("inst", cls.__name__, type(o).__name__); return super().__instancecheck__(o)
    def __subclasscheck__(cls, c): print("sub", cls.__name__, c.__name__); return super().__subclasscheck__(c)
class A(metaclass=Loud): pass
class B(A): pass
print(isinstance(A(), A), isinstance(B(), A), isinstance(1, A), issubclass(B, A), issubclass(A, A), issubclass(int, A))
print(isinstance(B(), (int, A)), isinstance(3, int | A))
class No(type):
    def __instancecheck__(cls, o): return False
    def __subclasscheck__(cls, c): return False
class N(metaclass=No): pass
class M(N): pass
print(isinstance(N(), N), isinstance(M(), N), issubclass(M, N), issubclass(N, N))
class Yes(ABCMeta):
    def __instancecheck__(cls, o): return True
class Y(metaclass=Yes): pass
print(isinstance(4, Y), issubclass(int, Y))
class Even(ABC):
    @classmethod
    def __subclasshook__(cls, c): return False if c.__name__.startswith("X") else NotImplemented
class XE(Even): pass
class E(Even): pass
print(issubclass(XE, Even), isinstance(XE(), Even), issubclass(E, Even), isinstance(E(), Even), isinstance(5, Even))
Even.register(int); print(isinstance(5, Even), isinstance(True, Even), isinstance("", Even))
class Color(Enum): RED = 1
class Num(IntEnum): ONE = 1
print(isinstance(Color.RED, Color), isinstance(Num.ONE, int), isinstance(1, Num), issubclass(Num, Enum))
class Bag:
    def __iter__(self): return iter(())
class Both(Bag):
    def __len__(self): return 0
print([isinstance(x, c) for x in (Bag(), Both(), [], 5) for c in (Iterable, Sized, Mapping)])
print(b"ab".__bytes__(), hasattr(b"", "__bytes__"), hasattr("", "__bytes__"))
try: raise KeyError(1)
except LookupError as e: print(isinstance(e, Exception), type(e).__name__)
