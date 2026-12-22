import abc
from abc import ABC, ABCMeta, abstractmethod
from collections.abc import Iterable, Mapping, Sized, Sequence, Hashable, Callable, MutableMapping
class Shape(ABC):
    @abstractmethod
    def area(self): ...
    @property
    @abstractmethod
    def name(self): ...
    @classmethod
    @abstractmethod
    def make(cls): ...
    @staticmethod
    @abstractmethod
    def util(): ...
    def show(self): return f"{self.name}:{self.area()}"
print(sorted(Shape.__abstractmethods__))
def t(f):
    try: print(f())
    except Exception as e: print(type(e).__name__, e)
t(lambda: Shape())
class Half(Shape):
    def area(self): return 1
    name = "half"
print(sorted(Half.__abstractmethods__)); t(lambda: Half())
class Sq(Half):
    def __init__(self, s): self.s = s
    def area(self): return self.s ** 2
    @classmethod
    def make(cls): return cls(3)
    @staticmethod
    def util(): return "u"
print(Sq.__abstractmethods__, Sq.make().show(), Sq.util(), isinstance(Sq(1), Shape), issubclass(Sq, Shape), issubclass(Shape, Sq), isinstance(3, Shape))
class New(Shape):
    def __new__(cls, *a): return super().__new__(cls)
t(lambda: New(1))
class Duck: pass
@Shape.register
class Goose: pass
print(isinstance(Goose(), Shape), issubclass(Goose, Shape), isinstance(Duck(), Shape), issubclass(Goose, Half))
class Child(Goose): pass
print(isinstance(Child(), Shape)); t(lambda: Shape.register(5)); t(lambda: issubclass(5, Shape)); t(lambda: Sq.register(Shape))
class Hook(ABC):
    @classmethod
    def __subclasshook__(cls, C):
        if cls is Hook: return any("quack" in B.__dict__ for B in C.__mro__)
        return NotImplemented
class Q:
    def quack(self): pass
class SubHook(Hook): pass
print(isinstance(Q(), Hook), isinstance(Duck(), Hook), issubclass(SubHook, Hook), isinstance(Q(), SubHook))
class Meta(ABCMeta):
    def __instancecheck__(cls, o): print("check", cls.__name__); return super().__instancecheck__(o)
class M(metaclass=Meta): pass
print(isinstance(1, M), isinstance(M(), M))
class Meta2(ABCMeta):
    def __subclasscheck__(cls, o): print("sub", cls.__name__, o.__name__); return super().__subclasscheck__(o)
class M2(metaclass=Meta2): pass
class M3(M2): pass
print(isinstance("", M2), issubclass(int, M2))
for v in ([], {}, "", 1, len, iter([]), (x for x in ()), {1}, None): print([isinstance(v, c) for c in (Iterable, Mapping, Sized, Sequence, Hashable, Callable, MutableMapping)])
class A(ABC):
    @abstractmethod
    def f(self): return "base"
class B(A):
    def f(self): return super().f() + "+"
print(B().f()); 
class C(A): pass
C.f = lambda self: 5
t(lambda: C()); abc.update_abstractmethods(C); print(C().f(), C.__abstractmethods__)
class D(ABC):
    f = abc.abstractproperty(lambda s: 1)
    x = property(abstractmethod(lambda s: 1)); y = property(lambda s: 1, abstractmethod(lambda s, v: 1))
print(sorted(D.__abstractmethods__), type(D), type(D) is ABCMeta, D.__name__)
class E(int, metaclass=ABCMeta):
    @abstractmethod
    def g(self): ...
print(sorted(E.__abstractmethods__))
class Kw(ABC):
    def __init_subclass__(cls, tag=None, **k): super().__init_subclass__(**k); cls.tag = tag
class K2(Kw, tag="z"): pass
print(K2.tag, K2().tag)
