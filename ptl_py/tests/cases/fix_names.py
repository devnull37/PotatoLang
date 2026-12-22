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
