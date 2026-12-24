from collections import deque
import json, csv, io, operator
def t(f, *a):
    try: print(repr(f(*a)))
    except Exception as e: print(type(e).__name__, e)
t(lambda: None | 'a'); t(lambda: 'a' | None); t(lambda: None | None); t(lambda: None | int); t(lambda: int | 'a')
for a in ('a',):
    t(a.startswith, 3); t(a.startswith, 'a'); t(a.startswith, b'a'); t(a.endswith, (3,)); t(a.split, 3); t(a.rsplit, 3); t(a.ljust, 5, None); t(a.ljust, 5, 3); t(a.ljust, 5, 'ab'); t(a.strip, 3); t(a.replace, 3, 4); t(a.find, None); t(a.count, None); t(a.join, 3); t(a.partition, 3); t(a.index, []); t(a.center, 'a'); t(a.zfill, 'x')
t('a'.encode, None); t('a'.encode, 3); t(b'a'.decode, None); t('a'.encode, 'utf-8', None); t(str, b'a', 3)
for v in (2**70, -2**70, -1, 2**21, 2**33): t(chr, v)
for f in ('010', 'b', 's', '010s', '=10', '05.1f', 'x', 'd', '10c'): t(format, 1j, f); 
t(format, 1.5, 'b'); t(format, 1, 's'); t(format, 'a', 'd'); t(format, 'a', '=5'); t(format, [], 'd'); t(format, None, '5')
class LH:
    def __init__(s, v): s.v = v; s.i = 0
    def __length_hint__(s): return s.v
    def __iter__(s): return s
    def __next__(s):
        s.i += 1
        if s.i > 3: raise StopIteration
        return s.i
for v in (-1, 'a', 2**70, NotImplemented, 2.5, 3): t(operator.length_hint, LH(v))
t(operator.length_hint, iter([1, 2])); t(operator.length_hint, 5, 7)
t(json.loads, '\ufeff[]'); t(json.loads, '\ufeff[]'.encode()); t(json.loads, '[' * 5000); t(json.loads, '{"a":' * 5000)
class S(str): pass
class F(float): pass
t(lambda: S('a') < F(1)); t(lambda: sorted([S('a'), 1])); t(lambda: max(1, 'a')); t(lambda: S('a') + 1); t(lambda: F(1) + 'a')
t(pow, None, 1, 1); t(pow, 1.5, 1, 1); t(pow, 1, 1, None); t(pow, 'a', 1, 2); t(pow, 1, 'a', 2)
t(range(5).index, range(2)); t(range(5).index, 9); t(range(5).index, 'a'); t(range(5).index, 2.5)
from collections import namedtuple
N = namedtuple('N', 'a b'); n = N(1, 2)
def st(): n.a = 3
def st2(): n.c = 3
def dl(): del n.a
t(st); t(st2); t(dl)
