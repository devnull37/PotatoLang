# objects/p5.py
class Positive:
    def __set_name__(self, owner, name): self.name = name
    def __set__(self, obj, value):
        if value <= 0: raise ValueError(self.name)
        obj.__dict__[self.name] = value
class Item:
    price = Positive()
    def __init__(self, p): self.price = p
i = Item(5)
print(i.price == 5, getattr(i, 'price') == 5, i.__dict__)
try: del i.price
except AttributeError as e: print('AttributeError', e)
print(i.__dict__)

# objects/f_dictiter.py
d = {0: 'a', 1: 'b', 2: 'c'}
for k in d.keys():
    d[k + 100] = d.pop(k)
print(d)
d = {1: 1, 2: 2, 3: 3}
try:
    for k in reversed(d): del d[k]
    print(d)
except RuntimeError as e: print(e)

# objects/f_divmod.py
class Q:
    def __divmod__(s, o): return 'Q.divmod'
class Q2(Q):
    def __rdivmod__(s, o): return 'Q2.rdivmod'
class N(int):
    def __floordiv__(s, o): return 'floordiv'
    def __mod__(s, o): return 'mod'
print(divmod(Q(), Q2()), divmod(N(7), 2))

# objects/f_meta.py
class M(type):
    def __or__(cls, o): return 'M.or'
    def __ror__(cls, o): return 'M.ror'
    def __format__(cls, s): return 'M.format ' + s
class C(metaclass=M): pass
print(C | int, int | C)
try: print(f'{C:x}')
except TypeError as e: print('TypeError', e)

# objects/f_native_left.py
class Desc(int):
    def __lt__(self, o): return int.__gt__(self, o)
class S(str): pass
class A(int): pass
class B(int):
    def __radd__(self, o): return 'B.radd'
    def __eq__(self, o): return 'B.eq'
class R:
    def __rmod__(self, o): return 'rmod'
    def __str__(self): return 'R!'
print(Desc(1) > Desc(2), A(1) + B(2), A(1) == B(2), S('<%s>') % R())
class G(int):
    def __eq__(self, o): return NotImplemented
    def __add__(self, o): return NotImplemented
print(G(1) == G(1))
try: print(G(1) + G(2))
except TypeError as e: print('TypeError', e)

# objects/f_none.py
from collections.abc import Hashable
class RA:
    def __radd__(s, o): return 'ra'
class AO:
    __add__ = None
    __contains__ = None
    def __iter__(s): return iter([1])
for f in (lambda: AO() + RA(), lambda: 1 in AO()):
    try: print(f())
    except TypeError as e: print('TypeError', e)
class B:
    def __hash__(s): return 5
class C(B):
    def __eq__(s, o): return True
print(C.__hash__ is None, isinstance(C(), Hashable))

# objects/f_notimpl.py
class G(int):
    def __eq__(self, o): return NotImplemented
    def __add__(self, o): return NotImplemented
print(G(1) == G(1))
try: print(G(1) + G(2))
except TypeError as e: print('TypeError', e)

# objects/f_prepare.py
class NS(dict):
    def __missing__(self, k):
        if k.startswith('__'): raise KeyError(k)
        return 'auto ' + k
    def __setitem__(self, k, v):
        if not k.startswith('_'): print('set', k)
        super().__setitem__(k, v)
class P(type):
    @classmethod
    def __prepare__(m, n, b): return NS()
    def __new__(m, n, b, ns):
        print(type(ns).__name__)
        return super().__new__(m, n, b, dict(ns))
try:
    class Q(metaclass=P):
        a = 1
        a = 2
        c = b
    print(Q.a, Q.c)
except NameError as e: print('NameError', e)
class Q(metaclass=P):
    a = 1

# objects/f_userdict.py
from collections import ChainMap, UserDict
try: print(ChainMap({'a': 1}) | {'b': 2}, {'b': 2} | ChainMap({'a': 1}))
except TypeError as e: print(e)
try: print(UserDict(a=1) | {'b': 2}, {'b': 2} | UserDict(a=1))
except TypeError as e: print(e)

# objects/p1.py
# an int subclass that only changes one operator; the inherited int method of the left side must answer
class Desc(int):
    "sorts from high to low"
    def __lt__(self, o): return int.__gt__(self, o)
print(Desc(1) > Desc(2), Desc(1) < Desc(2), Desc(5) > 3, 3 > Desc(5))
class Tag(str):
    def __eq__(self, o): return NotImplemented if type(o) is not Tag2 else True
    __hash__ = str.__hash__
class Tag2(str): pass
print(Tag('a') == Tag('a'), Tag('a') != Tag('a'), Tag('a') == 'a', [Tag('a')] == [Tag('a')])
class A(int): pass
class B(int):
    def __eq__(self, o): return 'B.eq'
    def __lt__(self, o): return 'B.lt'
    __hash__ = int.__hash__
print(A(1) == B(2), A(1) > B(2), B(2) == A(1), 1 == B(2))

# objects/p2.py
class R:
    def __rmod__(self, o): return 'rmod'
    def __radd__(self, o): return 'radd'
    def __str__(self): return 'R!'
    def __rmul__(self, o): return 'rmul'
class S(str): pass
print('<%s>' % R(), S('<%s>') % R())
class A(int): pass
class B(int):
    def __radd__(self, o): return 'B.radd'
    def __rsub__(self, o): return 'B.rsub'
    def __rmul__(self, o): return 'B.rmul'
print(A(1) + B(2), A(1) - B(2), A(1) * B(2), 1 + B(2), B(1) + B(2), B(1) + A(2))
class L(list): pass
class M(list):
    def __radd__(self, o): return 'M.radd'
print(L([1]) + M([2]), [1] + M([2]), M([1]) + M([2]))
class T(tuple): pass
print(T((1,)) + R(), [1] + R(), [1] * R() )

# programs/w04.py
import traceback, sys
def parse(v): return int(v)
def load(v): return parse(v)
def fmt(e):
    tb = e.__traceback__
    while tb.tb_next: tb = tb.tb_next
    return f"{type(e).__name__} in {tb.tb_frame.f_code.co_name}, line {tb.tb_lineno}"
try: load("x")
except ValueError as e: print(fmt(e))

# programs/w11.py
import enum, types
class Color(enum.Enum): RED = 1
m = Color.__members__
print(m)
print(str(m), type(m), type(m) is types.MappingProxyType)
class Q: a = 1
v = types.MappingProxyType({"x": Color.RED})
print(v, f"{v}", str(v))

