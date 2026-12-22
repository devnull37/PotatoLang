import collections
import copyreg
import datetime
import decimal
import enum
import fractions
import io
import os
import pickle
import uuid
from dataclasses import dataclass, field


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


def trip(x):
    return pickle.loads(pickle.dumps(x))


values = [None, True, False, 0, -1, 2**70, -(3**90), 1.5, -0.0, float('inf'), '', 'héllo ☃', b'', b'\x00\xff', bytearray(b'ab'),
          (), (1,), [1, [2, (3, {4: 'five'})]], {}, {1: 2, 'a': None, (1, 2): [3]}, set(), {1, 2, 3}, frozenset({'x'}), 1 + 2j,
          range(1, 10, 3), slice(1, 2), Ellipsis, NotImplemented, int, str, len, print, ValueError, type(None)]
for v in values:
    r = trip(v)
    print(repr(r) if not callable(r) else r.__name__, type(r).__name__, r == v)
print(str(trip(float('nan'))))

shared = [1, 2]
data = [shared, shared, {'s': shared}]
r = trip(data)
print(r, r[0] is r[1], r[0] is r[2]['s'], r[0] is shared)
loop = [1]
loop.append(loop)
r = trip(loop)
print(r, r[1] is r)
d = {'k': 'v'}
d['self'] = d
r = trip(d)
print(r['self'] is r, r['k'])


class Point:
    def __init__(self, x, y):
        self.x, self.y = x, y

    def __eq__(self, other):
        return (self.x, self.y) == (other.x, other.y)

    def __hash__(self):
        return hash((self.x, self.y))

    def norm(self):
        return abs(self.x) + abs(self.y)


class Node:
    def __init__(self, name, next=None):
        self.name, self.next = name, next


class Slotted:
    __slots__ = ('a', 'b')

    def __init__(self):
        self.a, self.b = 1, [2]


class Stateful:
    def __init__(self, n):
        self.n = n
        self.cache = 'big'

    def __getstate__(self):
        return {'n': self.n}

    def __setstate__(self, state):
        self.n = state['n']
        self.cache = 'rebuilt'


class Reduced:
    def __init__(self, a, b):
        print('init', a, b)
        self.a, self.b = a, b

    def __reduce__(self):
        return (Reduced, (self.a, self.b))


class MyList(list):
    pass


class MyDict(dict):
    pass


class MyInt(int):
    pass


class MyStr(str):
    def shout(self):
        return self.upper() + '!'


class MyError(Exception):
    def __init__(self, *args):
        super().__init__(*args)
        self.extra = len(args)


class Color(enum.Enum):
    RED = 1
    GREEN = 2


class Perm(enum.Flag):
    R = 4
    W = 2


Pair = collections.namedtuple('Pair', 'left right')


@dataclass
class Item:
    name: str
    qty: int = 0
    tags: list = field(default_factory=list)


@dataclass(frozen=True)
class Key:
    a: int
    b: str = 'b'


class Outer:
    class Inner:
        v = 3

        def __init__(self):
            self.w = 4


r = trip(Point(3, -4))
print(type(r).__name__, r.x, r.y, r.norm(), r == Point(3, -4))
pts = {Point(1, 2): 'a'}
print(trip(pts)[Point(1, 2)])
n = Node('a', Node('b'))
n.next.next = n
r = trip(n)
print(r.name, r.next.name, r.next.next is r)
r = trip(Slotted())
print(r.a, r.b)
r = trip(Stateful(5))
print(r.n, r.cache)
r = trip(Reduced(1, 'two'))
print(r.a, r.b)
m = MyList([1, 2])
m.tag = 't'
r = trip(m)
print(type(r).__name__, r, r.tag)
r = trip(MyDict(a=1))
print(type(r).__name__, r)
r = trip(MyInt(5))
print(type(r).__name__, r + 1)
r = trip(MyStr('hi'))
print(type(r).__name__, r.shout())
r = trip(MyError('boom', 2))
print(type(r).__name__, r, r.args, r.extra)
r = trip(KeyError('k'))
print(type(r).__name__, r)
print(trip(Color.RED), trip(Color.GREEN) is Color.GREEN, trip([Color.RED, Color.RED]), trip(Color))
print(trip(Perm.R | Perm.W) == Perm.R | Perm.W)
r = trip(Pair(1, [2]))
print(r, type(r) is Pair, r._asdict())
r = trip(Item('n', 2, ['x']))
print(r, r == Item('n', 2, ['x']))
print(trip(Key(1)), trip({Key(1): 2})[Key(1)])
r = trip(Outer.Inner())
print(type(r).__name__, r.v, r.w)
for v in [collections.deque([1, 2, 3], maxlen=4), collections.defaultdict(list, {'a': [1]}), collections.OrderedDict([('z', 1), ('a', 2)]),
          collections.Counter('hello'), datetime.date(2020, 2, 29), datetime.datetime(2021, 1, 2, 3, 4, 5, 6), datetime.timedelta(1, 2, 3),
          datetime.time(1, 2), datetime.datetime(2000, 1, 1, tzinfo=datetime.timezone.utc), decimal.Decimal('3.14'), fractions.Fraction(3, 9),
          uuid.UUID('12345678-1234-5678-1234-567812345678')]:
    r = trip(v)
    print(repr(r), r == v)
r = trip(collections.defaultdict(int))
r['q'] += 1
print(dict(r))


def top_level(x):
    return x * 2


print(trip(top_level)(21), trip(Point).__name__, trip([top_level, Point.norm])[0](1))


class Registered:
    def __init__(self, v):
        self.v = v


copyreg.pickle(Registered, lambda obj: (Registered, (obj.v + 1,)))
print(trip(Registered(1)).v)

buf = io.BytesIO()
pickle.dump([1, 2], buf)
pickle.dump({'second': True}, buf)
pickle.Pickler(buf).dump('third')
buf.seek(0)
print(pickle.load(buf), pickle.load(buf), pickle.Unpickler(buf).load())
p(lambda: pickle.load(buf))
with open('lib_pickle_tmp.bin', 'wb') as f:
    pickle.dump({'saved': (1, 2)}, f, protocol=pickle.HIGHEST_PROTOCOL)
with open('lib_pickle_tmp.bin', 'rb') as f:
    print(pickle.load(f))
os.remove('lib_pickle_tmp.bin')
p(lambda: pickle.loads(b''))
p(lambda: pickle.dumps((i for i in [])))
print(pickle.HIGHEST_PROTOCOL, issubclass(pickle.PicklingError, pickle.PickleError), issubclass(pickle.UnpicklingError, Exception))


def local_fail():
    def inner():
        pass
    try:
        pickle.dumps(inner)
    except (AttributeError, pickle.PicklingError) as e:
        print('local function not picklable')


local_fail()
