import collections
import datetime
import decimal
import itertools
import math
import operator

for x in ('abc', 'é', (1,), [1], {1: 2}, {1}, b'a', bytearray(b'a'), range(3), collections.deque([1])):
    print(type(iter(x)).__name__, end=' ')
    if isinstance(x, (str, tuple, list, range, bytes, dict)):
        print(type(reversed(x)).__name__)
    else:
        print('-')
d = {1: 2}
print(type(iter(d.values())).__name__, type(iter(d.items())).__name__, type(reversed(d.values())).__name__, type(reversed(d.items())).__name__, type(reversed(d.keys())).__name__)
it = iter(range(3))
print(isinstance(it, type(iter(range(1)))), type(it) is type(iter(range(5))), type(it), list(it))
print(itertools.count(5), itertools.repeat('a', 2), itertools.count(2, 3), itertools.repeat([1]), itertools.count(0.5))
r = itertools.repeat('a', 2)
next(r)
print(r)

for a, b in ((datetime.date(2024, 1, 1), 1), (decimal.Decimal(1), 1.5), (datetime.timedelta(1), 'x'), (collections.deque(), 1)):
    for op in ('+', '<'):
        try:
            a + b if op == '+' else a < b
        except TypeError as e:
            print(e)

e = SyntaxError('bad', ('f', 1, 2, 'text'))
print(e.filename, e.lineno, e.offset, e.text, e.msg, SyntaxError('x').lineno)
try:
    compile('x = (', '<s>', 'exec')
except SyntaxError as e:
    print(e.lineno)
try:
    undefined_name
except NameError as e:
    print(e.name)
print(d.keys().mapping[1], d.values().mapping, repr(d.items().mapping))
print(bytearray(b'a\'b'), repr(bytearray(b'"\'')), bytearray(b'x'))
print(True.as_integer_ratio(), (-3).as_integer_ratio())
print(SystemExit(1, 2).code, SystemExit(3).code, SystemExit().code)
for f, v in ((math.log, 0), (math.log, -1.5), (math.log2, 0), (math.log10, -(10 ** 400))):
    try:
        f(v)
    except ValueError as e:
        print(e)
print(math.perm(5, None), math.perm(5, 2))
q = collections.deque('ab')
try:
    q.remove('q')
except ValueError as e:
    print(e)
try:
    range(3)['a']
except TypeError as e:
    print(e)
a = [1]
print(operator.iconcat(a, [2]), a)
print(__builtins__.__class__.__name__, getattr(__builtins__, 'len')([1, 2]), __builtins__.print is print)
print([n for n in dir(0) if not n.startswith('_')])
print([n for n in dir(0.5) if not n.startswith('_')])
print([x for x in {20, 4, 12, 36, 28}])
for x in {20, 4, 12, 36, 28}:
    print(x, end=' ')
print()
s = {20, 4, 12, 36, 28}
print(list(s), list(set([20, 4, 12, 36, 28])))

type Vector = list[float]
type Pair[T] = tuple[T, T]
type Tree = list[Tree] | int


def first[T](xs: list[T]) -> T:
    return xs[0]


class Box[K, V]:
    pass


print(Vector, Pair, Vector.__value__, Pair.__type_params__, Pair[int], Tree.__value__, Vector.__name__)
print(first.__type_params__, Box.__type_params__, first([3]), Box[int, str].__name__ if hasattr(Box[int, str], '__name__') else 'Box')

# private names, state hooks of copy, soft keywords, exec namespaces
class Secret:
    __count = 0
    class Inner:
        __z = 3
        def get(self): return self.__z
    def __init__(self):
        self.__hidden = f'{type(self).__name__}'
        Secret.__count += 1
    def __private(self, k=2): return f'{self.__hidden}{self.__count:>3} {k}'
    def show(self): return self.__private(), self.__private(k=5), f'{self.__private.__name__} {self.__private.__qualname__}'
    @staticmethod
    def make(): return [__x for __x in range(3)]
s = Secret()
print(Secret.Inner().get(), s.show(), sorted(vars(s)), sorted(k for k in vars(Secret) if '__' in k and 'S' in k), Secret.make(), s._Secret__private())
def plain():
    __y = 1
    return __y
print(plain())
class _Under:
    __a = 1
    def f(self): return self.__a
print(_Under().f(), [k for k in vars(_Under) if k.endswith('__a')])
class ___:
    __b = 2
print(___.__b)
class One: __c = 4; d = __c + 1
print(One._One__c, One.d)
try: s.__hidden
except AttributeError as e: print(e)
class P:
    def __get(self): raise ValueError('x')
    def go(self): self.__get()
try: P().go()
except ValueError as e:
    pass
import copy
class W:
    def __init__(self): self.keep, self.drop = [1], 2
    def __getstate__(self): return {'keep': self.keep}
    def __setstate__(self, st): self.__dict__.update(st); self.drop = 'restored'
w = W()
for c in (copy.copy(w), copy.deepcopy(w)):
    print(vars(c), c.keep is w.keep)
class G:
    def __init__(self, a): self.a = a; self.cache = object()
    def __getstate__(self): d = dict(self.__dict__); del d['cache']; return d
print(sorted(vars(copy.deepcopy(G([1])))), sorted(vars(copy.copy(G(1)))))
class R:
    def __init__(self, a, b): self.a, self.b = a, b
    def __reduce__(self): return (R, (self.a, self.b), {'extra': [self.a]})
r = copy.deepcopy(R([1], 2)); print(r.a, r.b, r.extra, r.extra[0] is r.a, vars(copy.copy(R(1, 2))))
class Cy:
    def __setstate__(self, st): self.__dict__.update(st)
x = Cy(); x.me = x; y = copy.deepcopy([x, x]); print(y[0] is y[1], y[0].me is y[0], y[0] is x)
import keyword
print(keyword.issoftkeyword('match'), keyword.issoftkeyword('if'))
ns = {}
exec('def sq(n): return n * n\nres = sq(3)', {}, ns)
print(sorted(ns))
g = {}
exec('"""doc"""\nv = 1', g)
print(sorted(g), g['__doc__'])
