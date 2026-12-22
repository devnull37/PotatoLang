import collections
import collections.abc as abc
import dataclasses
import getopt
import io
import logging
import math
import sys
import types

for x in ([], (), {}, 'a', None, 1, print, len, int, lambda: 0, collections.deque(), iter([]), range(1)):
    print(int(isinstance(x, abc.Callable)), int(isinstance(x, abc.Sequence)), int(isinstance(x, abc.MutableSequence)), int(isinstance(x, abc.Sized)), end='; ')
print()

stream = io.StringIO()
log = logging.getLogger('t')
h = logging.StreamHandler(stream)
h.setFormatter(logging.Formatter('%(funcName)s:%(lineno)d %(message)s'))
log.addHandler(h)
log.propagate = False


def work():
    log.warning('a')
    log.error('b %d', 1)


work()
log.critical('c')
print(stream.getvalue(), end='')


@dataclasses.dataclass(slots=True)
class P:
    x: int
    y: int = 0


p = P(1)
print(p, P.__slots__, hasattr(p, '__dict__'))
try:
    p.z = 1
except AttributeError as e:
    print('AttributeError')

mod = types.ModuleType('fake', 'its doc')
mod.value = 7
sys.modules['fake'] = mod
import fake
from fake import value
print(fake.value, value, fake.__name__, fake.__doc__, 'fake' in sys.modules, 'math' in sys.modules, sys.modules is sys.modules)

opts, rest = getopt.getopt(['-v', '--name=bo', '-n3', '--count', '4', 'f1', '-x'], 'vn:', ['name=', 'count='])
print(opts, rest)
print(getopt.gnu_getopt(['a', '-v', 'b', '--', '-v'], 'v'))
for bad in (['-z'], ['--nope'], ['-n'], ['--name']):
    try:
        getopt.getopt(bad, 'n:', ['name='])
    except getopt.GetoptError as e:
        print(e, '|', e.opt)

try:
    str(10 ** 5000)
except ValueError as e:
    print(str(e)[:40])
sys.set_int_max_str_digits(6000)
print(len(str(10 ** 5000)), sys.get_int_max_str_digits(), len(str(int('7' * 5500))))
sys.set_int_max_str_digits(0)
print(len(str(math.factorial(2000))))
try:
    sys.set_int_max_str_digits(10)
except ValueError as e:
    print(e)

b = io.BytesIO(b'hello')
view = b.getbuffer()
print(view.nbytes, bytes(view[1:3]))
view.release()

# warnings carry the line of the frame that `stacklevel` names
import warnings
def old(): warnings.warn('old() is deprecated', DeprecationWarning, stacklevel=2)
def caller():
    old()
with warnings.catch_warnings(record=True) as caught:
    warnings.simplefilter('always')
    caller()
    old()
    warnings.warn('plain')
    warnings.warn_explicit('explicit', UserWarning, 'f.py', 7)
base = caught[2].lineno
for w in caught[:3]:
    print(w.category.__name__, w.message, w.lineno - base)
print(caught[3].filename, caught[3].lineno)

# type(name, bases, ns) runs the metaclass of the bases
class Registry(type):
    seen = []
    def __new__(mcls, name, bases, ns):
        cls = super().__new__(mcls, name, bases, ns)
        mcls.seen.append(name)
        return cls
class Plugin(metaclass=Registry):
    pass
Dyn = type('Dyn', (Plugin,), {'x': 1})
print(Registry.seen, type(Dyn).__name__, Dyn.x)
import types, hashlib, io, binascii
print(types.new_class('N', (Plugin,)).__name__, Registry.seen[-1])
print(hashlib.file_digest(io.BytesIO(b'abc'), 'sha256').hexdigest()[:16])
print(binascii.hexlify(b'\xde\xad\xbe\xef', ':'), binascii.hexlify(b'\xde\xad\xbe\xef', sep=b'-', bytes_per_sep=2))
from http import HTTPStatus, HTTPMethod
print(HTTPStatus(404).phrase, HTTPStatus.OK, int(HTTPStatus.CREATED), HTTPStatus(503).is_server_error, HTTPMethod.GET, HTTPStatus['TEAPOT' if False else 'IM_A_TEAPOT'].value)

# generic alias names, number ABCs, exit codes
from typing import Generic, TypeVar, List
T = TypeVar('T')
class Box(Generic[T]):
    pass
print(Box[int].__name__, Box[str].__qualname__, List[int]._name if hasattr(List[int], '_name') else '')
import numbers, fractions, decimal, sys
print(isinstance(fractions.Fraction(1, 3), numbers.Rational), isinstance(decimal.Decimal(1), numbers.Number), isinstance(decimal.Decimal(1), numbers.Real))
for code in ((), (None,), (0,), ('m',), (1, 2)):
    try:
        sys.exit(*code) if len(code) < 2 else sys.exit(code)
    except SystemExit as e:
        print(e.code, e.args, f'[{e}]')
