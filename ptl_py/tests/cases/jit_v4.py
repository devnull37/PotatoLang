# k1
class V:
    def __add__(s, o): raise ValueError('add')
def f(o):
    seen = []
    try: raise KeyError('k')
    except KeyError:
        for i in range(300):
            try: o + 1
            except ValueError as e:
                c = repr(e.__context__)
                if c not in seen: seen.append(c)
    return seen
print(f(V()))

# k3
# reraise in a helper method, reached through an operator
class Log:
    def __lshift__(s, msg):
        print(msg); raise
try:
    try: 1 / 0
    except ZeroDivisionError: Log() << 'failed'
except BaseException as e: print(repr(e))

# w1
import sys
class W:
    def __enter__(s): return s
    def __exit__(s, *a): return sys.exc_info()[0] is None
def w():
    for i in range(300):
        with W(): raise ValueError(i)
    return 'none raised'
try: print(w())
except ValueError as e: print('raised', e)

# x1
import sys, traceback
class M:
    def __enter__(s): return s
    def __exit__(s, *a):
        print(sys.exc_info()[0])
        raise RuntimeError('cleanup failed')
class T:
    def __enter__(s): return s
    def __exit__(s, *a): traceback.print_exc(file=sys.stdout); return True
def f():
    with M(): raise ValueError('body')
try: f()
except RuntimeError as e: print(repr(e.__context__))
class R:
    def __enter__(s): return s
    def __exit__(s, t, v, b):
        if t: raise
try:
    with R(): raise ValueError('again')
except BaseException as e: print(repr(e))

# x2
def g():
    yield 1
    yield 2
try: raise KeyError('k')
except KeyError:
    it = g(); next(it)
    try: it.throw(ValueError('v'))
    except ValueError as e: print(repr(e.__context__))

# x3
import contextlib, asyncio, traceback
@contextlib.contextmanager
def cm():
    try: yield 1
    except ValueError as e: raise KeyError('new') from e
    finally: print('fin')
def f():
    try: raise IndexError('first')
    except IndexError:
        with cm(): raise ValueError('v')
try: f()
except KeyError as e: print(repr(e.__cause__), repr(e.__context__), repr(e.__context__.__context__))
async def w():
    try: await asyncio.sleep(5)
    except asyncio.CancelledError as e: print(repr(e.__context__)); raise
async def main():
    t = asyncio.create_task(w()); await asyncio.sleep(0)
    try: raise KeyError('k')
    except KeyError:
        t.cancel()
        try: await t
        except asyncio.CancelledError as e: print(repr(e.__context__))
    async def ex(): raise ValueError('ex')
    r = await asyncio.gather(ex(), return_exceptions=True)
    try: raise KeyError('k')
    except KeyError:
        try: await ex()
        except ValueError as e: print(repr(e.__context__))
    class AM:
        async def __aenter__(s): pass
        async def __aexit__(s, *a): raise RuntimeError('aexit')
    try:
        async with AM(): raise ValueError('body')
    except RuntimeError as e: print(repr(e.__context__))
asyncio.run(main())
def sub():
    try: yield 1
    except ValueError as e: yield repr(e.__context__)
def outer():
    try: raise KeyError('k')
    except KeyError: yield from sub()
o = outer(); next(o); print(o.throw(ValueError('v')))

# u2
class A:
    def __init__(s, n): s.n = n
    def __eq__(s, o): print('eq called on', s.n); return s.n == o.n
    def __lt__(s, o): print('lt called on', s.n); return s.n < o.n
    def __gt__(s, o): print('gt called on', s.n); return s.n > o.n
class B(A): pass
print(A('a') == B('b'))
print(A('a') < B('b'))

# u3
def g():
    try: yield 1
    except ValueError as e: yield repr(e.__context__)
def g2():
    yield 1
    yield 2
def drive():
    r = []
    try: raise KeyError('k')
    except KeyError as k:
        it = g(); next(it)
        r.append(it.throw(ValueError('v')))
        it = g(); next(it)
        v = ValueError('v'); r.append(it.throw(v))
        it = g2(); next(it)
        try: it.throw(ValueError('w'))
        except ValueError as e: r.append(repr(e.__context__))
        v = ValueError('q')
        try: raise v
        except ValueError as e: r.append(repr(e.__context__))
        it = g2(); next(it)
        try: it.throw(ValueError)
        except ValueError as e: r.append(repr(e.__context__))
    return r
print(drive())

# k2
import sys
class V:
    @property
    def p(s): return sys.exc_info()[0]
    def __getitem__(s, k): return sys.exc_info()[0]
    def __eq__(s, k): return sys.exc_info()[0] is None
    def __str__(s): return str(sys.exc_info()[0])
def f(o):
    seen = []
    try: raise KeyError('k')
    except KeyError:
        for i in range(300):
            r = o.p, o[1], o == 1, f'{o}'
            if r not in seen: seen.append(r)
    return seen
print(f(V()))

# base1
class M:
    def __enter__(s): return s
    def __exit__(s, *a): raise RuntimeError('cleanup')
for i in range(3):
    try:
        with M(): raise ValueError('body')
    except RuntimeError as e: print(repr(e.__context__))
def f():
    out = []
    for i in range(200):
        try:
            with M(): raise ValueError('body')
        except RuntimeError as e:
            c = repr(e.__context__)
            if c not in out: out.append(c)
    return out
print(f())

# cmp3
class A:
    def __eq__(s, o): return type(s).__name__
    __le__ = __ge__ = __lt__ = __gt__ = __ne__ = __eq__
class B(A): pass
class C(A):
    def __eq__(s, o): return 'own'
print(A() == B(), A() != B(), A() < B(), A() >= B(), A() == C(), B() == A())
class I(int):
    def __eq__(s, o): return 'I'
    __hash__ = None
print(1 == I(1), I(1) == 1)

# thr
def g():
    try: raise IndexError('own')
    except IndexError:
        try: yield 1
        except ValueError as e: yield repr(e.__context__)
def h():
    try: yield 1
    except ValueError as e: yield repr(e.__context__)
def call(o): return o.throw(ValueError('v'))
def run():
    r = []
    for mk in (g, h):
        for how in (call, lambda o: o.throw(ValueError('v'))):
            try: raise KeyError('k')
            except KeyError:
                o = mk(); next(o); r.append(how(o))
            o = mk(); next(o); r.append(how(o))
    return r
print(run())

# g3
import sys, traceback
class P:
    @property
    def p(self): raise ValueError('p')
    @property
    def q(self): return sys.exc_info()[0]
    def __add__(self, o): raise ValueError('add')
    def __radd__(self, o): return sys.exc_info()[0]
    def __getitem__(self, o): raise ValueError('item')
    def __setitem__(self, o, v): raise ValueError('setitem')
    def __delitem__(self, o): raise ValueError('delitem')
    def __contains__(self, o): raise ValueError('in')
    def __lt__(self, o): raise ValueError('lt')
    def __eq__(self, o): raise ValueError('eq')
    def __neg__(self): raise ValueError('neg')
    def __bool__(self): raise ValueError('bool')
    def __iter__(self): raise ValueError('iter')
    def __str__(self): raise ValueError('str')
    def __format__(self, s): raise ValueError('format')
    def __call__(self): raise ValueError('call')
    def __enter__(self): raise ValueError('enter')
    def __exit__(self, *a): pass
    def __getattr__(self, n): raise ValueError('getattr')
    def __setattr__(self, n, v): raise ValueError('setattr')
    def __delattr__(self, n): raise ValueError('delattr')
    def __iadd__(self, n): raise ValueError('iadd')
    def __hash__(self): raise ValueError('hash')
    def __len__(self): raise ValueError('len')
    def __index__(self): raise ValueError('index')
def rr(p): raise
class R:
    @property
    def r(self): raise
o = P()
def itr():
    raise ValueError('gen')
    yield
class N:
    def __iter__(self): return self
    def __next__(self): raise ValueError('next')
def a1(): o.p
def a2(): o + 1
def a3(): o[1]
def a4(): o[1] = 2
def a5(): del o[1]
def a6(): 1 in o
def a7(): o < 1
def a8(): o == 1
def a9(): -o
def b1(): not o
def b2():
    if o: pass
def b3():
    for x in o: pass
def b4(): f'{o}'
def b5(): f'{o!s}'
def b6(): o()
def b7():
    with o: pass
def b8(): o.zz
def b9(): o.zz = 1
def c1(): del o.zz
def c2():
    global o
    o += 1
def c3(): {o: 1}
def c4(): {o}
def c5(): len(o)
def c6(): [1][o]
def c7():
    for x in N(): pass
def c8(): x, y = N()
def c9(): [*N()]
def d1(): list(itr())
def d2(): sum(x for x in N())
def d3(): 'a'.join(N())
def d4(): sorted([1, 2], key=lambda x: o.p)
def d5(): list(map(lambda x: o.p, [1]))
def d6(): R().r
def d7(): next(itr())
def d8(): [x for x in N()]
def d9(): a, *b = N()
def e1(): print(*N())
def e2(): {**o}
def e3(): 1 < 2 < o
def e4(): str(o)
fs = [v for k, v in list(globals().items()) if len(k) == 2 and k[1].isdigit()]
for f in fs:
    # inline in handler, same frame
    src = f
    try: raise KeyError('outer')
    except KeyError:
        try: f()
        except Exception as e: print(f.__name__, repr(e), repr(e.__context__))
def same():
    out = []
    try: raise KeyError('outer')
    except KeyError:
        for i in range(120):
            for k in range(12):
                try:
                    if k == 0: o.p
                    elif k == 1: o + 1
                    elif k == 2: o[1]
                    elif k == 3: o < 1
                    elif k == 4:
                        for x in N(): pass
                    elif k == 5: o.zz = 1
                    elif k == 6: f'{o}'
                    elif k == 7:
                        with o: pass
                    elif k == 8: {o: 1}
                    elif k == 9: R().r
                    elif k == 10: x, y = N()
                    elif k == 11: 1 in o
                except Exception as e:
                    r = (k, repr(e), repr(e.__context__))
                    if r not in out: out.append(r)
        out.append(o.q); out.append(1 + o)
    return out
for r in same(): print(r)

