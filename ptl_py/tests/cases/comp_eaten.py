# h2
import itertools
class Pipe:
    """Joins with a limit, reading only what it needs."""
    def join(self, parts):
        return '|'.join(itertools.islice(parts, 3))
print(Pipe().join(str(n * n) for n in itertools.count()))

# b1
class Flag:
    def __init__(s, n): s.n = n
    def __bool__(s): print('bool', s.n); return False
print(any(Flag(1) and Flag(2) for _ in [0]))

# h1
items = [('a', 1), ('b', 2)]
def f(sep): return sep.join('{k}={v}'.format(**locals()) for k, v in items)
try: print(f(', '))
except Exception as e: print(repr(e))
def g(): return ', '.join('%(k)s=%(v)s' % locals() for k, v in items)
try: print(g())
except Exception as e: print(repr(e))
def h(): return ', '.join(eval('k + str(v)') for k, v in items)
try: print(h())
except Exception as e: print(repr(e))
def h2(): return ', '.join([eval('k + str(v)') for k, v in items])
try: print(h2())
except Exception as e: print(repr(e))

# q5
def lines(name):
    print('open', name)
    try:
        yield 'x'; yield 'error'; yield 'y'
    finally: print('close', name)
def check(n):
    if any('error' in l for l in lines(n)): print('bad', n)
    while all(l == 'x' for l in lines('w')): break
    else: print('else')
check('a')

# q6
import contextlib
@contextlib.contextmanager
def lock(n):
    print('lock', n)
    try: yield
    finally: print('unlock', n)
def src():
    with lock('a'):
        yield 1; yield 2; yield 3
def f():
    if any(x == 1 for x in src()): print('body')
    r = any(x == 1 for x in src()); print('next statement')
    if next((x for x in src()), None): print('body2')
f()

# gen1
# generator expression given to another method, reads only what is needed
import itertools
class P:
    def join(self, it):
        for x in it: return x
def src():
    for i in range(3):
        print('src', i); yield i
print(P().join(x for x in src()))
print(','.join(str(x) for x in src()))
sep = '-'
print(sep.join(str(x) for x in src()))

# g2
class A:
    n = 2
    xs = [1, 2]
    t = sum(x for x in xs)
    try: u = list(n for _ in xs)
    except NameError as e: print(e)
    def f(self): return 5
class C(A):
    def f(self):
        try: return sum(super().f() for _ in range(2))
        except Exception as e: return type(e).__name__, str(e)
    def g(self): return sum(__class__.n for _ in range(2))
print(A.t, C().f(), C().g())
fs = []
for k in range(3): fs.append(list((lambda: (i, k)) for i in range(3)))
print([[f() for f in g] for g in fs])
def cl():
    r = []
    for k in range(3): r.extend(tuple((lambda: i) for i in range(k + 1)))
    return [f() for f in r]
print(cl())
def w():
    if any((hit := x) > 3 for x in [1, 5, 7]): return hit, 'x' in locals()
print(w())
def loc(): return list(sorted(locals()) for q in [1])
print(loc())
def d(n):
    return 1 + max(d(n) for _ in [1])
c = 0
def dd():
    global c
    c += 1
    return sum(dd() for _ in [1])
try: dd()
except RecursionError as e: print('rec', e)
def nested(m): return sum(sum(max(y * z for z in range(1, 4)) for y in x) for x in m), any(all(y > 0 for y in x) for x in m)
print(nested([[1, 2], [3, -1]]))
x = 'glob'
print(set(x for x in 'aba') == {'a', 'b'}, x)
print(sum(x for x in [0.1] * 10), sum(x for x in [1, 2.5, 10**400 // 10**399, True]), sum((x for x in [1e308, 1e308, -1e308])), sum((x for x in [1j, 2, 0.1, 0.2])))
print(sum((x for x in [0.1] * 3), 1), sum((x for x in [(1,), (2,)]), ()), sum((x for x in [0.1, 0.2]), start=0.3))
print(sum(x for x in [2**62, 2**62, 1]), sum(x for x in [2**62, 2**62, 0.5]), sum(x for x in [True, True]), sum(x for x in []))
def gen_ctx():
    try: raise KeyError('k')
    except KeyError:
        try: return list(int('z') for _ in [1])
        except ValueError as e: return repr(e.__context__)
print(gen_ctx())
def gg():
    for i in range(3): yield sum(j for j in range(i)), next((j for j in range(i) if j), 'no')
print(list(gg()))

# g1
import traceback, sys
def tb(f, *a):
    try: print(f.__name__, 'ok', f(*a))
    except BaseException as e:
        t = traceback.format_exc().replace(__file__, 'F')
        print(f.__name__, '\n'.join(l for l in t.splitlines() if set(l) - set(' ~^')))
# user join
class J:
    def join(self, it):
        r = []
        for x in it:
            print('join got', x)
            r.append(x)
            if len(r) == 2: break
        return r
def show(x): print('make', x); return x
def j1(): return J().join(show(i) for i in range(4))
def j2(): return None.join(show(i) for i in range(2))
def j3(): return None.join(1 // 0 for i in range(2))
def nj(): return zqxj.join(show(i) for i in range(2))
def st():
    it = iter([1, 2])
    return list(next(it) for _ in range(3))
def st2():
    it = iter([1, 2])
    return sum(next(it) for _ in range(3))
def st3():
    it = iter([1, 2])
    try: return any(next(it) > 5 for _ in range(3))
    except StopIteration: return 'SI'
    except RuntimeError as e: return repr(e), repr(e.__cause__), repr(e.__context__)
def unb():
    r = sum(x * y for x in range(3))
    y = 1
    return r
def unb2():
    r = sum(x for x in y)
    y = 1
def z1(): return sum(1 / x for x in [1, 0])
def z2(): return sum(x for x in ['a'])
def z3(): return max(x for x in [1, 'a'])
def z4(): return max(x for x in [])
def z5(): return min((x for x in []), default=4)
def z6(): return sum(sum(1 / y for y in x) for x in [[1], [0]])
def z7(): return ','.join(x for x in ['a', 1])
def z8(): return dict((x, 1) for x in [1, []])
def z9(): return set(x for x in [1, []])
def z10(): return sorted(x for x in [1, 'a'])
def z11(): return sorted((x for x in [1, 'a']), key=lambda v: v.foo)
def z12(): return next((1 / x for x in [0]), None)
def z13(): return any(1 / x for x in [0])
def z14(): return tuple(x for x in 5)
def z15(): return sum((x for x in [[1], [2]]), [])
def z16(): return sum((x for x in [[1], 2]), [])
def z17(): return dict((x, y) for x, y in [(1, 2), (3,)])
class B:
    def __init__(self, v): self.v = v
    def __bool__(self): print('bool', self.v); return self.v
    def __repr__(self): return 'B%d' % self.v
def b1(): return any(x and y for x in [B(False), B(True)] for y in [B(False), B(True)])
def b2(): return all(x or y for x in [B(False), B(True)] for y in [B(False), B(True)])
def b3(): return any(not x for x in [B(True), B(False)])
class BB:
    def __bool__(self): raise ValueError('bb')
def b4(): return any(x for x in [BB()])
def b5(): return any(x and 1 for x in [BB()])
def b6(): return any(x for x in [1, 2] if BB())
for f in [j1, j2, j3, nj, st, st2, st3, unb, unb2, z1, z2, z3, z4, z5, z6, z7, z8, z9, z10, z11, z12, z13, z14, z15, z16, z17, b1, b2, b3, b4, b5, b6]: tb(f)


# names without a value in the item
def places(f):
    try: f()
    except Exception as e: print(type(e).__name__, e, [(t.name, t.lineno) for t in traceback.extract_tb(e.__traceback__)][1:])
def pa(): return sum(undefined for x in [1])
def pb(): return sum(
    undefined
    for x in [1])
def pc(): return sum(q for x in [1]); q = 1
def pd(): return [undefined for x in [1]]
def pe(): return any(undefined for x in [1])
def pf(): return list(undefined for x in [1])
def pg(): return dict((x, undefined) for x in [1])
def ph(): return max(sum(undefined for y in [x]) for x in [1])
for f in (pa, pb, pc, pd, pe, pf, pg, ph, lambda: next(undefined for x in [1]), lambda: ','.join(undefined for x in [1])): places(f)
