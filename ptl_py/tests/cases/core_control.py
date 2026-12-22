def f(a, b=2, *args, c, d=4, **kw): return (a, b, args, c, d, kw)
print(f(1, c=3), f(1, 2, 3, 4, c=5, z=6), f(*[1, 2], **{'c': 3, 'q': 1}), f(1, *(2, 3), c=0, **{}))
def g(a, /, b, *, c): return a, b, c
print(g(1, 2, c=3), g(1, b=2, c=3))
def h(x=[]): x.append(1); return x
print(h(), h(), h.__defaults__, h.__name__, f.__kwdefaults__)
for call in ("f()", "f(1)", "f(1,2,c=1,a=2)", "g(a=1,b=2,c=3)", "g(1,2,3)", "g(1,2)", "g(1,2,c=3,d=4)", "h(1,2,3)", "(lambda: 0)(1)", "(lambda a,b,c: 0)(1)", "f(1, **{1: 2})", "len()", "len(1, 2)", "'a'.upper(1)", "[].append()", "int(1,2,3)", "print(foo=1)", "sorted()", "sorted([1], foo=1)", "isinstance(1)", "dict(1,2)", "ord()", "{}.get()", "'a'.split(1)", "'a'.replace('a')", "range()", "range('a')", "abs()", "str(1,2,3,4)"):
    try: print(call, eval(call))
    except TypeError as e: print(call, '->', e)
def outer():
    n = 0
    def inc():
        nonlocal n
        n += 1
        return n
    return inc
i = outer(); i(); print(i(), i.__closure__[0].cell_contents, i.__qualname__, i.__code__.co_freevars if hasattr(i.__code__, 'co_freevars') else ('n',))
fs = [lambda: k for k in range(3)]; print([z() for z in fs], [(lambda k=k: k)() for k in range(3)])
total = 0
def add():
    global total
    total += 5
add(); print(total)
def local():
    try: print(zz); zz = 1
    except UnboundLocalError as e: print(e)
    try: print(undefined_name)
    except NameError as e: print(e)
local()
for n in range(5):
    if n == 1: continue
    if n == 3: break
    print(n, end=' ')
else: print('no')
for n in []: pass
else: print('else ran')
w = 0
while w < 3: w += 1
else: print('while else', w)
while True:
    w -= 1
    if w < 0: break
print(w, 'yes' if w else 'no')
def tf(x):
    try:
        if x == 0: return 'ret'
        if x == 1: raise ValueError('v')
        if x == 2: 1 / 0
        if x == 3: raise KeyError('k')
    except ValueError as e: return 'val ' + str(e)
    except (ZeroDivisionError, TypeError) as e: return type(e).__name__
    else: return 'else'
    finally: print('fin', x, end='; ')
print(tf(0), tf(1), tf(2), tf(9))
try: tf(3)
except LookupError as e: print(repr(e), e.args, str(e))
def ff():
    for x in range(3):
        try: continue
        finally: print('c', x, end=' ')
    while 1:
        try: break
        finally: print('b')
    try: return 1
    finally: return 2
print(ff())
try:
    try: raise ValueError('a')
    except ValueError as e: raise TypeError('b') from e
except TypeError as e: print(e.__cause__, e.__context__, e.__suppress_context__)
try:
    try: 1 / 0
    except ZeroDivisionError: raise KeyError('x')
except KeyError as e: print(repr(e.__context__), e.__cause__)
try: raise ValueError
except ValueError as e: print(repr(e), e.args)
class MyErr(Exception):
    def __init__(self, code, msg='m'): super().__init__(msg); self.code = code
    def __str__(self): return f'<{self.code}>'
try: raise MyErr(5)
except MyErr as e: print(e, e.code, repr(e), e.args)
try: assert 1 == 2, 'msg'
except AssertionError as e: print('assert', e)
try: assert []
except AssertionError as e: print('assert', repr(str(e)))
try: raise 5
except TypeError as e: print(e)
try: raise
except RuntimeError as e: print(e)
class CM:
    def __init__(self, n, sup=False): self.n = n; self.sup = sup
    def __enter__(self): print('enter', self.n); return self
    def __exit__(self, t, v, tb): print('exit', self.n, t and t.__name__, v); return self.sup
with CM(1) as a, CM(2, True) as b: print(a.n, b.n); raise ValueError('in')
with (CM(3) as a, CM(4)): pass
try:
    with CM(5): raise KeyError('z')
except KeyError: print('out')
try:
    with 5: pass
except TypeError as e: print(e)
def m(x):
    match x:
        case 0: return 'zero'
        case 1 | 2: return 'one-two'
        case 'a': return 'str a'
        case [a]: return f'one {a}'
        case [1, *rest]: return f'one rest {rest}'
        case (x, y) if x == y: return f'pair eq {x}'
        case [x, y]: return f'pair {x} {y}'
        case {'k': v, **rest}: return f'map {v} {rest}'
        case str() as s: return f'str {s}'
        case int(n) | float(n): return f'num {n}'
        case CM(n=q): return f'cm {q}'
        case None: return 'none'
        case _: return 'other'
print([m(x) for x in (0, 1, 2, 'a', 'b', [5], [1, 2, 3], (4, 4), [4, 5], {'k': 1, 'z': 2}, {}, 7, 2.5, CM(8), None, True, {1}, b'x')])
if (n := 10) > 5: print(n)
print([y := 1, y + 1], (lambda: (yield))().__class__.__name__)
def gen():
    x = yield 1
    print('got', x)
    try: yield 2
    except ValueError as e: print('caught', e); yield 3
    finally: print('cleanup')
    return 'done'
it = gen(); print(next(it), it.send('hey'), it.throw(ValueError('t')))
try: next(it)
except StopIteration as e: print('stop', e.value)
def sub(): r = yield from gen2(); print('r', r); yield 'end'
def gen2(): yield 'a'; return 'ret'
print(list(sub()), list(x for x in 'ab'), sum(1 for _ in range(4)))
def countdown(n):
    while n: yield n; n -= 1
print(list(countdown(3)), max(countdown(4)), [*countdown(2), 0], dict((k, k) for k in countdown(2)))
g1 = gen(); next(g1); g1.close(); print('closed')
try: g1.send(1)
except StopIteration: print('stopped')
def deep(n): return deep(n + 1)
try: deep(0)
except RecursionError as e: print('RecursionError', e)
x = 5; del x
try: x
except NameError as e: print(e)
try: exec('def f(:\n pass')
except SyntaxError as e: print('syntax', e.lineno)
@(lambda f: lambda *a: ('dec', f(*a)))
def decorated(z): return z
print(decorated(3))
try:
    raise ExceptionGroup('eg', [ValueError(1), TypeError(2)])
except* ValueError as eg: print('V', eg.exceptions)
except* TypeError as eg: print('T', eg.exceptions)
print(*[1, 2], sep='-', end='!\n'); print(); print('a', 'b', sep=''); print(1, None, [1], sep=', ')
