# control/p1.py
def f():
    try:
        try: raise KeyError(1)
        except KeyError as e: raise ValueError(2)
    except ValueError: pass
    return 'e' in locals()
print(f())
class A:
    try: 1/0
    except ZeroDivisionError as e: pass
print(hasattr(A, 'e'))

# control/p2.py
def f():
    try: raise ExceptionGroup('g', [KeyError(1)])
    except* KeyError:
        try: raise ExceptionGroup('h', [ValueError(2), TypeError(3)])
        except* ValueError: raise OSError(4)
    print('nothing was raised')
try: f()
except Exception as e: print(repr(e))

# control/p3.py
A = 0
def f():
    exec('global A\nA = 1')
    return A
print(f())
def g():
    d = {}
    exec('global B\nB = 2\nc = 3', globals(), d)
    return sorted(d)
print(g())

# control/p4.py
try:
    try: raise KeyboardInterrupt('k')
    except* KeyboardInterrupt as e: print(repr(e))
except TypeError as e: print('TypeError', e)
try:
    try: raise SystemExit(3)
    except* SystemExit: print('caught')
except TypeError as e: print('TypeError', e)

# control/p5.py
def f(): return 1 // 0
def gen():
    while True:
        try: yield 1
        except ValueError: pass
g = gen(); next(g)
try: raise KeyError('k')
except KeyError:
    try: raise ValueError(1)
    except ValueError as e: g.throw(e)
    try: f()
    except ZeroDivisionError as z: print(repr(z.__context__))

# control/p6.py
import asyncio
async def ag(): yield 1
async def m():
    g = ag(); print(await anext(g, 'done')); print(await anext(g, 'done'))
try: asyncio.run(m())
except StopAsyncIteration as e: print(repr(e))

# control/p7.py
class It:
    def __iter__(s): return s
    def __next__(s): return 1
    def close(s): print('closed')
def b(): yield from It()
g = b(); next(g); g.close()
class It2(It):
    def throw(s, *a): print('throw', a); return 3
def c(): yield from It2()
g = c(); next(g)
try: g.close()
except RuntimeError as e: print(e)
def r():
    try: yield 1
    except GeneratorExit: return 7
g = r(); next(g); print(g.close())

# control/p9.py
import sys
try: raise KeyError(1)
except KeyError: print(repr(sys.exception()))

# control/p10.py
import traceback
try:
    try:
        try: raise OSError('first')
        except OSError: raise ExceptionGroup('g', [ValueError(1), TypeError(2)])
    except* ValueError: pass
except ExceptionGroup as e: print(e.__suppress_context__, 'During handling' in ''.join(traceback.format_exception(e)))

