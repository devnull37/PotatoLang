# a subclass of list or str with its own `*`, and objects with `__index__` for islice
import itertools
from typing import NamedTuple
class Vec(NamedTuple):
    x: int
    y: int
    def __rmul__(self, k): return Vec(self.x * k, self.y * k)
print(2 * Vec(1, 2), Vec(1, 2) * 2)
class L(list):
    def __rmul__(self, k): return 'rmul'
    def __mul__(self, k): return 'mul'
class S(str):
    def __rmul__(self, k): return 'rmul'
class N(int):
    def __rmul__(self, k): return 'n'
print(2 * L([1]), L([1]) * 2, True * L(), 2 * S('a'), S('a') * 2, [1] * N(2), 'a' * N(2), 3 * N(2))
class I:
    def __index__(self): return 2
print(list(itertools.islice('abcdef', I())), list(itertools.islice('abcdef', I(), None, I())))
for bad in (-1, 'a', 1.5):
    try: itertools.islice('abc', bad)
    except Exception as e: print(type(e).__name__, e)
    try: itertools.islice('abc', 0, 3, bad)
    except Exception as e: print(type(e).__name__, e)
