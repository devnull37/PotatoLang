import traceback, sys
class My(Exception):
    def __init__(s, a, b=2): super().__init__(a, b); s.a = a
class Sub(My): pass
def loop(n):
    k = 0; o = []
    for i in range(n):
        try:
            if i % 3 == 0: raise ValueError(i)
            if i % 3 == 1: raise Sub(i)
            k += 1
        except ValueError as e: k += e.args[0]
        except (KeyError, My) as e:
            k += e.a
            if i % 7 == 0: o.append(repr(e))
        else: k += 100
        finally: k += 1000
    return k, o[-3:]
print(loop(300))
def nested(n):
    o = []
    for i in range(n):
        try:
            try: raise KeyError(i)
            except KeyError as e:
                try: {}[i]
                except KeyError as f: o.append((repr(f.__context__), f.__context__ is e))
                raise TypeError("t") from e
        except TypeError as e: o.append((repr(e.__cause__), repr(e.__context__), len(traceback.extract_tb(e.__traceback__))))
        try:
            try: raise KeyError(1)
            finally: o.append(i)
        except LookupError as e: o.append(str(e))
        try:
            try: int("x")
            except ValueError: raise
        except ValueError as e: o.append((str(e), [t.lineno for t in traceback.extract_tb(e.__traceback__)]))
        try: assert i < 0, "neg"
        except AssertionError as e: o.append(str(e))
    return o[-6:], len(o)
print(nested(200))
def ops(n):
    o = []; x = None; d = {1: 2}; l = [1]
    for i in range(n):
        for f in range(9):
            y = i
            try:
                y = "mid"
                if f == 0: y = l[5]
                elif f == 1: y = d[i + 7]
                elif f == 2: y = i // 0
                elif f == 3: y = 1 + "a"
                elif f == 4: y = x.foo
                elif f == 5: y = int("q")
                elif f == 6: y = min([])
                elif f == 7: a, b = l
                else: y = undefined_name
            except (IndexError, KeyError) as e: o.append((type(e).__name__, str(e), y))
            except ArithmeticError as e: o.append((str(e), y))
            except Exception as e: o.append((type(e).__name__, str(e), y))
    return o[-9:], len(o)
print(ops(150))
def callee(i):
    if i % 2: raise ValueError(i)
    return i
def calls(n):
    k = 0
    for i in range(n):
        try: k += callee(i)
        except ValueError as e: k -= e.args[0]; t = e.__traceback__
    return k, len(traceback.extract_tb(t))
print(calls(900))
def brk(n):
    k = 0
    for i in range(n):
        try:
            if i % 5 == 4: continue
            if i == n - 3: break
            raise StopIteration
        except StopIteration: k += 1; continue
        finally: k += 10
    return k
print(brk(400))
def gen(n):
    for i in range(n):
        try:
            if i % 2: raise ValueError(i)
            yield i
        except ValueError as e: yield -e.args[0]
        finally: yield "f"
print(list(gen(300))[-8:])
def unc(n):
    for i in range(n):
        try:
            if i % 2: raise ValueError(i)
            if i == n - 1: raise KeyError("out")
        except ValueError: pass
try: unc(301)
except KeyError as e: print(repr(e), repr(e.__context__), [(t.name, t.lineno) for t in traceback.extract_tb(e.__traceback__)])
def ctx(n):
    for i in range(n):
        try: raise ValueError(i)
        except ValueError:
            try: raise KeyError(i)
            except KeyError as e: r = repr(e.__context__), sys.exc_info()[0].__name__
        r2 = sys.exc_info()
    return r, r2
print(ctx(200))
class CM:
    def __init__(s, sw): s.sw = sw
    def __enter__(s): return s
    def __exit__(s, *a): log.append(a[0] and a[0].__name__); return s.sw
log = []
def withs(n):
    k = 0
    for i in range(n):
        with CM(True): raise ValueError(i)
        with CM(False): k += 1
        try:
            with CM(False): raise KeyError(i)
        except KeyError: k += 2
    return k, log[-3:]
print(withs(150))
def fin(n):
    for i in range(n):
        try:
            if i == n - 1: return "ret", i
            raise ValueError
        except ValueError: x = i
        finally:
            if i % 50 == 0: log.append(i)
print(fin(200), log[-3:])
