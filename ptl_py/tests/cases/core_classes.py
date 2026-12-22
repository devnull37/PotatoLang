class A:
    """doc"""
    count = 0
    def __init__(self, x): self.x = x; A.count += 1
    def get(self): return self.x
    @classmethod
    def make(cls, x): return cls(x * 2)
    @staticmethod
    def st(a): return a + 1
    @property
    def dbl(self): return self.x * 2
    @dbl.setter
    def dbl(self, v): self.x = v // 2
    def __repr__(self): return f'{type(self).__name__}({self.x})'
    def __eq__(self, o): return isinstance(o, A) and self.x == o.x
    def __hash__(self): return hash(self.x)
    def __lt__(self, o): return self.x < o.x
    def __add__(self, o): return A(self.x + (o.x if isinstance(o, A) else o))
    def __radd__(self, o): return A(o + self.x)
    def __len__(self): return self.x
    def __getitem__(self, i): return i * self.x if i < 5 else [][0]
    def __contains__(self, v): return v == self.x
    def __call__(self, *a): return ('called', a)
    def __bool__(self): return self.x != 0
    def __iter__(self): return iter(range(self.x))
class B(A):
    def __init__(self, x, y=0): super().__init__(x); self.y = y
    def get(self): return super().get() + self.y
a = A(3); b = B(4, 5)
print(a, b, a.get(), b.get(), A.count, B.count, A.make(2), B.make(3), A.st(1), a.st(2), a.dbl, A.__doc__, a == A(3), a != A(4), a < b, a + b, 1 + a, a + 1, len(a), a[2], 3 in a, a(1, 2), bool(A(0)), list(a), {a: 1}[A(3)], sorted([A(3), A(1)]), sum([A(1), A(2)]))
a.dbl = 20; print(a.x, a.__dict__, vars(b), isinstance(b, A), issubclass(B, A), type(b) is B, B.__mro__, B.__bases__, b.__class__.__name__, hasattr(a, 'y'), getattr(a, 'zz', 7))
try: A.st()
except TypeError as e: print(e)
try: A()
except TypeError as e: print(e)
try: a.nope
except AttributeError as e: print(e)
try: A.nope
except AttributeError as e: print(e)
class P:
    @property
    def r(self): return 1
try: P().r = 5
except AttributeError as e: print(e)
class S:
    __slots__ = ('a', 'b')
    def __init__(self): self.a = 1
s = S()
try: s.c = 1
except AttributeError as e: print(e)
try: s.b
except AttributeError as e: print(e)
class D:
    def __get__(self, o, t): return ('get', o is None, t.__name__)
    def __set__(self, o, v): print('set', v)
    def __set_name__(self, o, n): print('name', n)
class E: d = D()
E().d = 5; print(E().d, E.d)
class G:
    def __getattr__(self, n): return n.upper() if n != 'bad' else super().__getattribute__(n)
    def __setattr__(self, n, v): object.__setattr__(self, n, v * 2)
g = G(); g.q = 4; print(g.foo, g.q)
class M1:
    def hi(self): return ['M1']
class M2(M1):
    def hi(self): return ['M2'] + super().hi()
class M3(M1):
    def hi(self): return ['M3'] + super().hi()
class M4(M2, M3):
    def hi(self): return ['M4'] + super().hi()
print(M4().hi(), [c.__name__ for c in M4.__mro__])
try:
    class Bad(M1, M2): pass
except TypeError as e: print(e)
class Meta(type):
    def __new__(m, n, b, d, **k): d['tag'] = n.lower(); return super().__new__(m, n, b, d)
    def __call__(c, *a): o = super().__call__(*a); o.meta = True; return o
    def __len__(c): return 42
class UM(metaclass=Meta): pass
print(UM.tag, UM().meta, len(UM), type(UM).__name__)
class Sub:
    subs = []
    def __init_subclass__(cls, tag=None, **k): super().__init_subclass__(**k); cls.subs.append((cls.__name__, tag))
class S1(Sub, tag='t'): pass
print(Sub.subs)
class Sing:
    _i = None
    def __new__(cls, *a):
        if cls._i is None: cls._i = super().__new__(cls)
        return cls._i
print(Sing() is Sing())
class L(list):
    def total(self): return sum(self)
l = L([1, 2, 3]); l.append(4); print(l, l.total(), len(l), isinstance(l, list), l[1:], type(l[1:]).__name__, l == [1, 2, 3, 4], L())
class DD(dict):
    def __missing__(self, k): return k * 2
    def __setitem__(self, k, v): super().__setitem__(k, v + 1)
d = DD(a=1); d['b'] = 1; print(d, d['zz'], d.get('q'), len(d))
class I(int):
    def __add__(self, o): return I(int(self) + o + 100)
print(I(5) + 1, I(5) * 2, I(7), type(I(5) + 1).__name__, I('12'))
class St(str):
    def shout(self): return self.upper() + '!'
print(St('hi').shout(), St('a') + 'b', len(St('abc')), St('x') == 'x', {St('k'): 1}['k'])
class Fl(float): pass
class Tp(tuple):
    def __new__(cls, a, b): return super().__new__(cls, (a, b))
print(Fl(2.5) * 2, Tp(1, 2), Tp(1, 2)[0], isinstance(True, int))
class Cmp:
    def __init__(s, v): s.v = v
    def __le__(s, o): return s.v <= o.v
    def __gt__(s, o): return s.v > o.v
print(Cmp(1) <= Cmp(2), Cmp(1) < Cmp(2), Cmp(3) >= Cmp(2))
try: Cmp(1) + 1
except TypeError as e: print(e)
try: P() < P()
except TypeError as e: print(e)
class Ctx:
    def __format__(s, spec): return f'<{spec}>'
    def __str__(s): return 'str!'
print(f'{Ctx():abc}', format(Ctx(), 'x'), str(Ctx()), '%s' % Ctx(), f'{Ctx()!s:>6}')
class Idx:
    def __index__(s): return 2
print([1, 2, 3][Idx()], 'abc'[Idx():], hex(Idx()), range(Idx()), [0] * Idx())
class It:
    def __init__(s): s.n = 0
    def __iter__(s): return s
    def __next__(s):
        s.n += 1
        if s.n > 3: raise StopIteration
        return s.n
print(list(It()), [*It()], sum(It()), 2 in It(), dict(zip(It(), 'abc')))
class Old:
    def __getitem__(s, i):
        if i > 2: raise IndexError
        return i * i
print(list(Old()), 4 in Old(), [x for x in Old()])
T = type('T', (A,), {'z': 5, 'm': lambda self: self.z}); print(T(1).m(), T.__name__, T(2))
class IA:
    def __init__(s): s.v = []
    def __iadd__(s, o): s.v.append(o); return s
    def __matmul__(s, o): return 'mat'
    def __neg__(s): return 'neg'
    def __invert__(s): return 'inv'
    def __delitem__(s, k): print('del', k)
    def __setitem__(s, k, v): print('set', k, v)
    def __getitem__(s, k): return k
i = IA(); i += 1; i += 2; print(i.v, i @ 1, -i, ~i, i[1:2], i[1, 2], i[...], i[::3]); del i[5]; i['a'] = 3; i[0] += 1 if False else 1
from dataclasses import dataclass, field, asdict, replace
@dataclass(order=True)
class Pt:
    x: int
    y: int = 0
    tags: list = field(default_factory=list, compare=False)
p = Pt(1, 2); print(p, p == Pt(1, 2), p < Pt(2), asdict(p), replace(p, x=9), Pt.__annotations__)
@dataclass(frozen=True)
class Fz: a: str
try: Fz('x').a = 'y'
except Exception as e: print(type(e).__name__, e)
print({Fz('a'): 1}[Fz('a')])
from enum import Enum, IntEnum, auto, Flag
class Color(Enum):
    RED = 1; GREEN = auto(); ALIAS = 1
    def low(self): return self.name.lower()
print(Color.RED, repr(Color.GREEN), Color(2), Color['RED'], Color.RED.value, list(Color), Color.ALIAS is Color.RED, Color.RED.low(), Color.RED == 1, len(Color), Color.RED in Color)
try: Color(9)
except ValueError as e: print(e)
class N(IntEnum): ONE = 1; TWO = 2
print(N.ONE + 1, N.TWO > N.ONE, N(1), f'{N.ONE}', [10, 20, 30][N.ONE], N.ONE == 1)
from abc import ABC, abstractmethod
class Shape(ABC):
    @abstractmethod
    def area(self): ...
    @property
    @abstractmethod
    def nm(self): ...
try: Shape()
except TypeError as e: print(e)
class Sq(Shape):
    nm = 'sq'
    def area(self): return 4
print(Sq().area(), isinstance(Sq(), Shape))
from typing import Generic, TypeVar, Optional, Protocol, runtime_checkable, NamedTuple, TypedDict
TT = TypeVar('TT')
class Stack(Generic[TT]):
    def __init__(self) -> None: self.items: list[TT] = []
    def push(self, x: TT) -> None: self.items.append(x)
k = Stack[int](); k.push(1); print(k.items)
@runtime_checkable
class HasX(Protocol):
    def get(self): ...
print(isinstance(a, HasX), isinstance(5, HasX))
class NT(NamedTuple):
    a: int
    b: str = 'z'
print(NT(1), NT(1).b, NT(2, 'q')._asdict())
class TD(TypedDict, total=False): a: int
print(TD(a=1))
def gen_fn[T](x: T) -> T: return x
class Box[T]:
    def __init__(self, v: T): self.v = v
print(gen_fn(3), Box(4).v); type Alias = list[int]; print(Alias)
print(a.__init__.__name__, A.get.__qualname__, a.get.__self__ is a, a.get.__func__ is A.get, A.__module__, callable(a), callable(A), callable(5))
