# jit/t1c
# a class with an __init__ that only reads
n = 0
class Lim(Exception):
    def __init__(self): self.at = n
def count():
    global n
    n = n + 1
    raise Lim
bad = 0
for i in range(200):
    try: count()
    except Lim as e:
        if e.at != i + 1: bad += 1
print("wrong:", bad, "n:", n)

# jit/t1
g = 0
seen = []
class E(Exception):
    def __init__(self):
        global g
        seen.append(g)
        g = g + 1000
def f(i):
    global g
    g = i * 2
    raise E
def main():
    s = 0
    for i in range(300):
        try:
            f(i)
        except E:
            s += g
    return s
print(main(), sum(seen), seen[:4], seen[-4:], g)

# jit/t11
# default heat: many runs
g = 0
class E(Exception):
    def __init__(self):
        global g
        g = g + 1000
def f(i):
    global g
    g = i * 2
    raise E
def main(n):
    s = 0
    for i in range(n):
        try: f(i)
        except E: s += g
    return s
print(main(200000))

# jit/t1b
class E(Exception):
    def __init__(self):
        raise ValueError("inner")
def f(i):
    raise E
def main():
    c = {}
    for i in range(300):
        try:
            1 // 0
        except ZeroDivisionError as z:
            try:
                f(i)
            except ValueError as v:
                k = type(v.__context__).__name__
                c[k] = c.get(k, 0) + 1
    return c
print(main())

# jit/t3
import sys
class B:
    def __init__(self, m): self.m = m
    def __bool__(self):
        if self.m % 50 == 49: raise ValueError(self.m)
        return self.m % 2 == 0
class A:
    def __init__(self, v): self.v = v
    def __eq__(self, o): return B(self.v)
    def __lt__(self, o): return B(self.v)
def ctx():
    c = {}
    a = [A(i) for i in range(50)]
    for r in range(20):
        for x in a:
            try: 1 // 0
            except ZeroDivisionError:
                try:
                    if x == 3: c['y'] = c.get('y', 0) + 1
                    if x < 3: c['z'] = c.get('z', 0) + 1
                except ValueError as v:
                    k = type(v.__context__).__name__
                    c[k] = c.get(k, 0) + 1
    return c
print(ctx())
# ranges
def rng(n):
    out = []
    for i in range(n):
        r = range(i, i + 3)
        q = r
        w = q
        out.append(r is q and q is w)
        r = range(2)
        s = 0
        for a in q:
            for b in r: s += a * b
        for a in w: s += a
        out.append(s)
        t = (q, r)
        out.append(t[0] is w)
    return sum(out)
print(rng(200))
R = range(3)
def rg(n):
    global R
    s = 0
    for i in range(n):
        R = range(i % 5)
        for x in R: s += x
        s += look()
        Q = R
        s += Q is R
    return s
def look(): return len(R)
print(rg(300))
# exception groups in a loop: names after handlers
def ex(n):
    out = 0
    last = None
    for i in range(n):
        try:
            if i % 3 == 0: raise KeyError(i, [i])
            if i % 3 == 1: raise ValueError([i, i])
            out += 1
        except KeyError as e:
            last = e.args[1]
            out += last[0]
        except ValueError as e:
            last = e.args[0]
            x = last
        else:
            out += len(last)
        if last: out += last[0]
    return out
print(ex(300))
# iterators that end
def it(n):
    s = 0
    for i in range(n):
        l = [[i, j] for j in range(4)]
        k = enumerate(l)
        l = None
        for j, x in k: s += j * x[1]
        s += x[0]
        z = zip([(1, i)], [[2]])
        for a, b in z: s += a[0]
        z = 5
        s += a[1] + b[0]
        m = iter({('k', i): [i]}.items())
        for a, b in m: pass
        m = 1
        s += a[1] + b[0]
    return s
print(it(200))

# core/ag2
import asyncio
async def ag(n):
    for i in range(n): yield i
async def co():
    r = 0
    async for x in ag(60000): r += x
    return r
async def co2(): return sum([x async for x in ag(60000)])
for f in co, co2:
    for k in range(3):
        try: r = asyncio.run(f())
        except BaseException as e: r = repr(e)
        print(f.__name__, r)

# core/agjit
import asyncio
async def ag():
    for i in range(3): yield i
async def co(): return [x async for x in ag()]
for i in range(60):
    try: r = asyncio.run(co())
    except BaseException as e: print(i, repr(e)); break
print(r)

# core/p_exstar
import sys
def f():
    try: raise ExceptionGroup('g', [ValueError(1), TypeError(2), KeyError(3)])
    except* ValueError as e:
        print(repr(sys.exc_info()[1]))
        raise OSError('new')
    except* TypeError as e: print('type', e.exceptions)
try: f()
except BaseException as e: print(repr(e))
def h():
    try: raise ExceptionGroup('g', [ValueError(1), KeyError(3)])
    except* ValueError: raise
try: h()
except BaseException as e: print(repr(e))
def r():
    for i in range(3):
        try: raise ExceptionGroup('g', [ValueError(i)])
        except* ValueError as e: raise OSError('x')
try: r()
except OSError: print('OSError')
except ExceptionGroup as e: print('group', e.exceptions)

# core/p_meta_ga
class M(type):
    def __getattr__(cls, n): return 'made ' + n
class A(metaclass=M): pass
print(A.red)
print(getattr(A, 'blue'), hasattr(A, 'x'))

# core/meta
log = []
class M(type):
    def __getattribute__(cls, n):
        log.append(n)
        if n == 'boom': raise AttributeError('no boom')
        return super().__getattribute__(n)
    def __getattr__(cls, n):
        log.append('ga ' + n)
        if n == 'zz': raise AttributeError(n)
        return 'dyn ' + n
class A(metaclass=M):
    x = 1
    def f(self): return 'f'
    @classmethod
    def c(cls): return cls.__name__
    @staticmethod
    def s(): return 's'
class B(A): pass
def run(f):
    r = []
    for i in range(80):
        log.clear()
        try: v = f()
        except Exception as e: v = repr(e)
        v = (v, tuple(log))
        if v not in r: r.append(v)
    print(r)
run(lambda: A.x)
run(lambda: B.x)
run(lambda: A.boom)
run(lambda: A.other)
run(lambda: A.zz)
run(lambda: hasattr(A, 'zz'))
run(lambda: getattr(A, 'zz', 5))
run(lambda: A.s())
run(lambda: A.c())
run(lambda: A.f(None))
run(lambda: B.f(None))
run(lambda: A.__name__)
run(lambda: A().f())
run(lambda: isinstance(A(), A))
run(lambda: str(A))
run(lambda: A().c())
def w(): A.x = A.x + 1; return A.x > 0
run(w)
class M2(type):
    def __getattribute__(cls, n): return type.__getattribute__(cls, n)
class A2(metaclass=M2):
    y = 2
    def g(s): return 'g'
    __name__ = 'body'
run(lambda: (A2.y, A2.__name__, A2().__name__, A2.g(0), A2.__dict__['y'], A2.__mro__[0] is A2))
class M3(type):
    def __getattribute__(cls, n): return object.__getattribute__(cls, n)
class A3(metaclass=M3): z = 1
run(lambda: A3.z if 1 else 0)
class P(type):
    @property
    def __name__(cls): return 'prop'
class E1(metaclass=P): pass
print(E1.__name__)
class P2(type):
    def __call__(cls, *a): return ('call', a)
    def __len__(cls): return 7
    def __getitem__(cls, k): return k
    def __iter__(cls): return iter('ab')
    def __contains__(cls, k): return k == 3
    def __eq__(cls, o): return True
    def __ne__(cls, o): return 'ne'
    def __lt__(cls, o): return 'lt'
    def __hash__(cls): return 5
    def __bool__(cls): return False
    def __add__(cls, o): return 'add'
    def __or__(cls, o): return 'or'
class E2(metaclass=P2): pass
class E3(E2): pass
run(lambda: (E2(1), len(E2), E2[3], list(E2), 3 in E2, E2 == 5, E2 != 5, E2 < 3, 3 > E2, hash(E2), bool(E2), E2 + 1, E2 != E3, 5 != E2))

# core/p_close
def g():
    try: yield 1
    except GeneratorExit as e: print(repr(e.__context__)); raise
try: raise KeyError('k')
except KeyError:
    it = g(); next(it); it.close()

# core/close
import sys, asyncio
def g():
    try: yield 1
    except GeneratorExit as e: print(repr(e.__context__)); raise
def g2():
    try: yield 1
    finally:
        try: raise ValueError('cleanup')
        except ValueError as e: print('chain', repr(e.__context__), repr(e.__context__.__context__))
def g3():
    try: yield from g()
    finally: pass
for mk in g, g2, g3:
    try: raise KeyError('k')
    except KeyError:
        it = mk(); next(it); it.close()
def g4():
    try: yield 1
    except GeneratorExit: raise ValueError('v')
try: raise KeyError('k')
except KeyError:
    it = g4(); next(it)
    try: it.close()
    except ValueError as e: print(repr(e.__context__), repr(e.__context__.__context__))
async def ag():
    try: yield 1
    except GeneratorExit as e: print('ag', repr(e.__context__)); raise
async def m():
    try: raise KeyError('k')
    except KeyError:
        a = ag(); await a.__anext__(); await a.aclose()
        a = ag(); await a.__anext__()
        try: await a.athrow(ValueError('t'))
        except ValueError as e: print(repr(e.__context__))
        async def bad(): raise TypeError('b')
        for how in (bad(), asyncio.create_task(bad()), asyncio.gather(bad()), asyncio.wait_for(bad(), 1)):
            try: await how
            except TypeError as e: print(repr(e.__context__))
        try:
            async with asyncio.TaskGroup() as tg: tg.create_task(bad())
        except* TypeError as eg: print(repr(eg.__context__), repr(eg.exceptions[0].__context__), repr(sys.exc_info()[1]))
        async with asyncio.timeout(10): print(repr(sys.exc_info()[1]))
        try:
            async with asyncio.timeout(1): await asyncio.sleep(5)
        except TimeoutError as e: print(repr(e.__context__), repr(e.__cause__), repr(e.__context__.__context__))
asyncio.run(m())
# except*
def st(k):
    try:
        try: raise ExceptionGroup('g', [ValueError(1), TypeError(2), KeyError(3)])
        except* ValueError as e:
            print(repr(sys.exc_info()[1]))
            if k == 1: raise OSError('new')
            if k == 2: raise
            if k == 3: raise e
            if k == 4: 1 / 0
        except* TypeError as e:
            if k == 1: raise IndexError('i') from None
    except BaseException as e:
        def ch(e, d=0):
            if e is None or d > 5: return '-'
            return (repr(e), ch(e.__cause__, d + 1), ch(e.__context__, d + 1), [ch(x, d + 1) for x in getattr(e, 'exceptions', ())])
        print(k, ch(e))
for k in range(5): st(k)
def st2():
    try: raise ValueError('plain')
    except* ValueError as e: print(repr(e), repr(e.exceptions[0].__context__), repr(e.__context__))
st2()
# misc
e = ValueError('self')
try: raise e from e
except ValueError as x: print(x.__cause__ is x, x.__context__)
a, b = ValueError('a'), ValueError('b')
a.__context__ = b; b.__context__ = a
try:
    try: raise KeyError
    except KeyError: raise a
except ValueError as x: print(repr(x.__context__), repr(b.__context__))
class CM:
    def __enter__(s): return s
    def __exit__(s, t, v, tb):
        s.v = v; raise v
try:
    with CM(): raise ValueError('same')
except ValueError as x: print(repr(x.__context__))
def rec():
    try: rec()
    except RecursionError as e: return repr(e.__context__)
print(rec())
class BadExc(Exception):
    def __init__(s): raise TypeError('in init')
try:
    try: raise KeyError('k')
    except KeyError: raise BadExc
except TypeError as x: print(repr(x.__context__))
try:
    try: raise KeyError('k')
    except KeyError: raise 5
except TypeError as x: print(repr(x), repr(x.__context__))
try:
    try: raise KeyError('k')
    except (5, 6): pass
except TypeError as x: print(repr(x), repr(x.__context__))
try:
    try: raise KeyError('k')
    except undefined: pass
except NameError as x: print(repr(x), repr(x.__context__))

# core/clsev
class A:
    a = [eval('k') for k in range(3)]
    b = [sorted(x for x in locals() if x[0] != '_') for k in range(1)]
print(A.a, A.b)

# core/inter
a = {8, 1, 16, 3}
print(list(a))
d = dict.fromkeys([16, 3, 24, 8, 1, 5])
l = [16, 3, 24, 8, 1, 5]
s = set(l)
print(list(a.intersection(d)), list(a.intersection(l)), list(a.intersection(s)), list(a & s))
b = set(a); b.intersection_update(d); print(list(b))
b = set(a); b.intersection_update(l); print(list(b))
b = set(a); b &= s; print(list(b))
b = a.intersection(d); print(list(b.intersection(d)), list(b.intersection(l)))
print(list(a.intersection(d.keys())), list(a & d.keys()), list(d.keys() & a))

# core/pct2
def t(f, a):
    try: return f % a
    except Exception as e: return repr(e)
print(t('%(a)s %s', {'a': 1}))
print(t('%s %(a)s', {'a': 1}))
print(t('%(a)s %s', {'a': 1, 'b': 2}))

# builtins/r1_slice_abort
class Pos(int): pass
print([1, 2, 3][Pos(1):])

# builtins/r2_range_index
print(range(5).index(2.0), range(3, 9, 2).index(7.0))
class Any:
    def __eq__(self, o): return True
print(Any() in range(3), range(5).count(Any()))
class P(int): pass
print(range(3, 9).index(P(5)))

# builtins/r3_intersection
print({1}.intersection([1.0, 2]), {0, 8}.intersection([16, 8, 0]))
x = {0, 8}; x.intersection_update([16, 8, 0]); print(x)
print({0, 8}.intersection({16: 1, 8: 1, 0: 1}))

# builtins/r4_self_and_views
x = {16, 1, 2, 3, 4}
print(x, x & x, x | x, x.intersection(x))
d = dict.fromkeys([16, 1, 2, 3, 4])
print(d.keys() & [4, 3, 2, 1, 16], d.keys() - [7], d.keys() | [8], d.keys() ^ [8], {8, 0, 16} & d.keys())
d = dict.fromkeys([8, 0])
print(d.keys() & [0, 8, 5], d.keys() | [16], d.keys() ^ [16], d.keys() - [5])

# builtins/r5_percent
for f in ('%(a)s %s', '%(a)*d'):
    try: print(f % {'a': 1})
    except Exception as e: print(type(e).__name__, e)

# builtins/r6_length_hint
import operator
class L:
    def __length_hint__(self): raise TypeError('x')
try: print(operator.length_hint(L(), 4), operator.length_hint(L()))
except TypeError as e: print('TypeError', e)
print([operator.length_hint(i) for i in (iter('abc'), iter({1: 2}), iter({1, 2}), reversed([1, 2]))])

# builtins/r7_index_mul
class I:
    def __init__(self, n): self.n = n
    def __index__(self): return self.n
for f in (lambda: I(2) * 'ab', lambda: I(2) * [1], lambda: bytearray(b'ab') * I(2), lambda: chr(I(10**30))):
    try: print(f())
    except Exception as e: print(type(e).__name__, e)

