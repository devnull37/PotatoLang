# Edge cases of built-in functions and types, found by a comparison with CPython.
import csv
import re
from collections import Counter, OrderedDict, defaultdict, deque, namedtuple


def t(name, f):
    try:
        r = repr(f())
    except Exception as e:
        r = type(e).__name__ + ': ' + str(e)
    print(name, '=>', r)


class I:
    def __init__(self, n):
        self.n = n

    def __index__(self):
        return self.n


B = 10 ** 30

print('-- csv')
r = csv.DictReader(['name,n', '# note,', 'a,1', 'b,2'])
r.fieldnames


class Lines:
    line_num = 1

    def __init__(self, it):
        self.it = it

    def __iter__(self):
        return self

    def __next__(self):
        self.line_num += 1
        return next(self.it)


r.reader = Lines(row for row in r.reader if not row[0].startswith('#'))
print(list(r), r.line_num)
r = csv.DictReader(['a,b', '1,2', '3,4', '5,6'])
print(next(r))
r.reader = csv.reader(['x,y', 'z,w'])
print(next(r), next(r), r.line_num)
print(list(csv.DictReader(['a,b', '1,2', '', '3,4,5', '6'], restkey='k', restval='v')))
for v in ['5', 2.5, None, True, [1], B, -B]:
    t('limit', lambda: csv.field_size_limit(v))
print(csv.field_size_limit(), list(csv.reader(['a,b'])))
print(csv.field_size_limit(3), csv.field_size_limit())
t('long field', lambda: list(csv.reader(['abcd,b'])))
print(csv.field_size_limit(131072))

print('-- order of sets')
c = {1, 2, 3}
c.discard(1)
c.add(4)
c.add(9)
print(c)
c = {1, 2, 3, 40, 50, 60}
c -= {1, 2}
c.add(33)
print(c)


def numbers(seed):
    while True:
        seed = (seed * 1103515245 + 12345) % 2 ** 31
        yield seed >> 8


g = numbers(7)
total = 0
for size, top in [(4, 12), (9, 40), (30, 200), (90, 5000), (200, 1000)] * 6:
    def some(k):
        return [next(g) % (2 * top) - top for _ in range(next(g) % (k + 1))]
    x = set(some(size))
    for step in range(30):
        y = some([3, size, size * 3][next(g) % 3])
        op = next(g) % 17
        if op == 0:
            x -= set(y)
        elif op == 1:
            x ^= set(y)
        elif op == 2:
            x |= set(y)
        elif op == 3:
            x &= set(y)
        elif op == 4:
            x = x - set(y)
        elif op == 5:
            x = x ^ set(y)
        elif op == 6:
            x = x.difference(y)
        elif op == 7:
            x = x.difference(set(y), y[:3])
        elif op == 8:
            x = x.symmetric_difference(y)
        elif op == 9:
            x.difference_update(y)
        elif op == 10:
            x.symmetric_difference_update(y)
        elif op == 11:
            x.symmetric_difference_update(dict.fromkeys(y))
        elif op == 12:
            x.update(dict.fromkeys(y))
        elif op == 13:
            x = set(dict.fromkeys(y))
        elif op == 14:
            x = set(defaultdict(int, dict.fromkeys(y)))
        elif op == 15:
            for k in y:
                x.discard(k)
        else:
            for k in y:
                x.add(k)
        for k in x:
            total = (total * 31 + k) % 1000000007
    print(size, len(x), total, list(x)[:8])
x = {1, 2, 3}
x -= x
print(x)
x = {1, 2, 3}
x ^= x
print(x, frozenset([3, 1]) - frozenset([1]), type(frozenset([1]).difference([1])).__name__)

print('-- enumerate')
print(list(enumerate('ab', 2 ** 63 - 1)))
print(list(enumerate('ab', 2 ** 70)), list(enumerate('ab', -2 ** 63 - 1)), list(enumerate('ab', I(2 ** 70))))
for i, v in enumerate('abc', 2 ** 63 - 2):
    print(i, v)
e = enumerate([5, 6], start=2 ** 63 - 1)
print(next(e), next(e), next(e, None), type(e).__name__)
print(dict(enumerate('abc', 2 ** 63 - 2)))
t('start', lambda: enumerate('a', 1.5))

print('-- bounds')
for x, y in [('abc', 'c'), (b'abc', b'c'), (bytearray(b'abc'), b'c')]:
    for n in ['find', 'rfind', 'index', 'rindex', 'count', 'startswith', 'endswith']:
        for a in [(0, B), (-B,), (B,), (-B, B), (0, -B), (I(-B), I(B)), (None, B)]:
            t(n, lambda: getattr(x, n)(y, *a))
for x in [[1, 2], (1, 2), deque([1, 2])]:
    for a in [(0, B), (-B,), (B,), (-B, B), (0, -B), (I(-B), I(B)), (0, 'a'), (None,), (1.5,)]:
        t('index', lambda: x.index(2, *a))
print([1, 2, 3][I(-B):I(B)], 'abc'[I(1):I(B)])


class Grow:
    def __eq__(self, o):
        items.append(9)
        return False


items = [1, Grow(), 3]
print(items.index(9))
items = [1, Grow(), 3]
print(items.index(9, 0, 100))
items = [1, Grow(), 3]
print(items.index(9, -2))

print('-- percent')


class G:
    def __getitem__(self, k):
        return 'item ' + str(k)


class R:
    def __rmod__(self, o):
        return 'rmod'

    def __str__(self):
        return 'R!'


class D(dict):
    def __repr__(self):
        return 'D!'


P = namedtuple('P', 'a b')
for a in [[1], [], range(3), memoryview(b'x'), G(), {}, Counter('a'), re.match('a', 'a'), list[int], int | None, 1, None, 1.5,
          {1}, deque(), 'x', b'x', bytearray(b'x'), int, (), (1,), I(1), R(), P(1, 2)]:
    t('str', lambda: 'a' % a)
    t('bytes', lambda: b'a' % a)
t('key', lambda: '%(a)s' % [1])
t('key', lambda: '%(a)s' % G())
t('key', lambda: '%(a)s' % Counter('a'))
t('key', lambda: '%(a)s' % OrderedDict(a=1))
t('key', lambda: '%(a)s %(b)s' % D(a=1, b=2))
t('key', lambda: b'%(a)d' % {b'a': 1})
print('%s' % Counter('a'), '%s' % D(), '%r' % D(), '%s' % R(), '%s-%s' % P(1, 2), '%s' % [1])
for f in ['%5%', '%-%', '%.3%', '%l%', '% %', '%0%', '%y', '%', '%5', '%%', '%d%%']:
    for a in [(), 1, (1,), {}]:
        t(f, lambda: f % a)
        t(f, lambda: f.encode() % a)
t('%(a)%', lambda: '%(a)%' % {'a': 1})
t('%*%', lambda: '%*%' % (1, 2))
for a in [True, 65, I(66), 'x', 'xy', '', b'x', 1.5, None, [1], -1, 2 ** 64, I(2 ** 70), 0x110000]:
    t('%c', lambda: '%c' % (a,))
    t('%3c', lambda: '%3c|' % (a,))
for a in [True, 65, I(66), 'x', b'x', b'xy', bytearray(b'z'), 1.5, None, -1, 256, 2 ** 64, I(2 ** 70)]:
    t('b%c', lambda: b'%c' % (a,))

print('-- reversed deque')
q = deque([1, 2, 3])
i = reversed(q)
next(i)
q.append(1)
t('append', lambda: list(i))
q = deque([1, 2, 3])
i = reversed(q)
next(i)
q.pop()
t('pop', lambda: list(i))
q = deque([1, 2])
i = reversed(q)
print(next(i), next(i))
q.append(3)
t('at the end', lambda: list(i))
print(list(reversed(deque('abc'))))

print('-- numbers in bytes')
for x in ['\u0663\u0664'.encode(), '1\u00a0'.encode(), '1\u0085'.encode(), '\u20031'.encode(), b'\xff1', b'\x1c12', b'', b'zz', b' 12 ',
          b'1_0', b'1\x00', bytearray(b'\xb2'), bytearray(b'zz')]:
    t('int', lambda: int(x))
    t('int 16', lambda: int(x, 16))
    t('float', lambda: float(x))
t('int 0', lambda: int(b'', 0))
t('int', lambda: int(memoryview(b'12')))
for x in ['z' * 250, b'z' * 250, 'z' * 198, 'z' * 199, '\u0663\u0664', '1\u00a0']:
    t('int', lambda: int(x))
t('int', lambda: int('?' * 250, 16))

print('-- texts of errors')
for n in ['find', 'rfind', 'index', 'rindex', 'count', 'partition', 'rpartition', 'removeprefix', 'removesuffix']:
    for a in [None, 1, b'a']:
        t(n, lambda: getattr('abc', n)(a))
t('replace', lambda: 'abc'.replace(None, 'x'))
t('replace', lambda: 'abc'.replace('x', None))
t('replace', lambda: 'abc'.replace('x', 1))
for n in ['find', 'rfind', 'index', 'rindex', 'count']:
    for a in ['b', None, 1.5, True, 98, I(98), 256, -1, B, [1]]:
        t(n, lambda: getattr(b'abc', n)(a))
t('find', lambda: 'abc'.find('b', 'x'))
t('find', lambda: b'abc'.find(b'b', 'x'))
t('startswith', lambda: b'abc'.startswith(b'b', 0, 1.5))
t('slice', lambda: [1]['a':])
t('sort', lambda: [2, 1].sort(None))
t('sort', lambda: [2, 1].sort(None, key=len))
t('sort', lambda: list.sort([2, 1], None))
t('sort', lambda: [2, 1].sort(foo=1))

print('-- hash of keys that are known')


class K:
    def __init__(self, v):
        self.v = v

    def __hash__(self):
        print('hash', self.v)
        return 1

    def __eq__(self, o):
        return self.v == o.v

    def __repr__(self):
        return 'K%d' % self.v


a = {K(1): 1}
b = {K(2): 2, K(3): 3}
s = {K(4), K(5)}
print('known')
print({**a, **b}, a | b, dict.fromkeys(b), dict.fromkeys(b, 7), len(dict.fromkeys(s)), len(set(b)), len(frozenset(b)))
a.update(b)
print(a)
a |= b
e = set()
e.update(b)
e.update(a)
print(len(e), len(s | e), len(e - s), len(e ^ s))
print('asked')
print(len(set([K(1), K(2)])), len(dict.fromkeys([K(6)])))
print(dict.fromkeys({1: 2}), dict.fromkeys({3}, 4), OrderedDict.fromkeys({1: 2}), defaultdict.fromkeys({1: 2}))

print('-- format of complex numbers')
for c in [1.5 - 2j, 2j, complex(-0.0, 1.5), 12345 + 1j, complex(1e20, -0.0), complex('nan'), complex(-1e-9, float('inf')), 0j]:
    for f in ['', '.1', '.0', '+', ' ', '-', ',', '_', '#', 'z', '#.0f', 'z.0f', '.2f', '+.2f', '#g', '#.3', '+.2', '20', '<20', '^+20.3',
              '*>20,.1f', 'e', '.3E', '12,']:
        t(f, lambda: format(c, f))
for f in ['010', '=10', 'd', 's']:
    t(f, lambda: format(1j, f))

print('-- sort')


def touch(f):
    x = [3, 1, 2]

    def key(v):
        f(x)
        return v
    try:
        x.sort(key=key)
        print('ok', x)
    except ValueError as e:
        print(e, x)


def each(*fs):
    def f(x):
        for g in fs:
            g(x)
    return f


def cut(x):
    del x[:]


def cut2(x):
    del x[::2]


def empty(x):
    x[:] = []


def times0(x):
    x *= 0


def times3(x):
    x *= 3


def add(x):
    x.append(1)


for f in [each(add, list.pop), each(add, list.clear), each(add, cut), each(add, cut2), each(add, empty), each(add, times0),
          each(add), each(lambda x: x.insert(0, 1), lambda x: x.remove(1)), each(lambda x: x.extend([1]), list.pop),
          list.clear, cut, cut2, empty, times0, times3, lambda x: x.extend([]), lambda x: x.sort(), lambda x: x.reverse()]:
    touch(f)
x = [1, 2, 3]
x.clear()
x.append(4)
y = [1]
y *= 0
y += [5]
del x[::-1]
print(x, y)


class N:
    def __init__(self, v):
        self.v = v

    def __lt__(self, o):
        print('lt', self.v, o.v)
        return NotImplemented

    def __gt__(self, o):
        print('gt', self.v, o.v)
        return self.v > o.v


print([n.v for n in sorted([N(3), N(1), N(2)])])
print(sorted([3, 1], key=N))
print([n[0].v for n in sorted([[N(3)], [N(1)]])])


class Twice:
    def __init__(self):
        self.n = 0

    def __lt__(self, o):
        self.n += 1
        return NotImplemented if self.n % 2 else True


print(len(sorted([Twice(), Twice()])))

print('-- slices, None and ranges')
t('get', lambda: {}[1:2])
d = {}
d[1:2] = 'a'
print(d, d[1:2], slice(1, 2) in d, {slice(1): 2})
del d[1:2]
print(d, hash(slice(1, 2)), hash(slice(None, None)), hash(slice(1, 2)) == hash(slice(1, 2, None)))
t('hash', lambda: hash(slice([], 1)))
t('or', lambda: None | None)
print(None | int, int | None)
R9 = range(9)
print(R9[::2], R9[2:100], R9[5:2], R9[::-2], R9[-100:3], R9[20:-20:-1], R9[1:7:3], range(10)[::-1], range(0)[::-1])
print(range(3, 20, 4)[1:3], range(3, 20, 4)[10:], range(3, 20, 4)[::-3], range(20, 3, -4)[::2], range(20, 3, -4)[4:1:-1])
for a in range(-4, 5):
    for b in (-9, -2, 0, 3, None):
        for c in (-3, -1, 1, 2):
            total = (total * 31 + sum(map(hash, (range(1, 12, 3)[a:b:c].start, range(1, 12, 3)[a:b:c].stop)))) % 1000000007
print(total)

print('-- iter with a sentinel')


class E:
    def __init__(self, n, bad=False):
        self.n = n
        self.bad = bad

    def __eq__(self, o):
        print('eq', self.n, o.n)
        if self.bad:
            raise ValueError('eq')
        return self.n == o.n


i = iter([E(1), E(2), E('end')].pop, E(1))
print(next(i).n, next(i).n, next(i, None))
i = iter(lambda: E(1), E('end', True))
for _ in range(3):
    t('next', lambda: next(i))
