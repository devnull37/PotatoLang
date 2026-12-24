import sys


def names(e, d=0):
    if e is None: return None
    if isinstance(e, BaseExceptionGroup): return type(e).__name__, e.message, [names(x) for x in e.exceptions], names(e.__cause__), names(e.__context__) if d < 2 else ''
    return repr(e), names(e.__cause__), names(e.__context__) if d < 2 else ''


def g():
    return ExceptionGroup('g', [ValueError(1), TypeError(2), ExceptionGroup('in', [KeyError(3), ValueError(4)])])


def run(f):
    try: print(f.__name__, 'ok', f())
    except BaseException as e: print(f.__name__, names(e))


def again():
    try: raise g()
    except* ValueError: raise
def named():
    try: raise g()
    except* ValueError as e: raise e
def new():
    try: raise g()
    except* ValueError as e: raise OSError('new')
    except* TypeError as e: print('type', e.exceptions)
def two():
    try: raise g()
    except* ValueError as e: raise OSError('new') from e
    except* TypeError as e: raise OSError('newer') from None
    except* KeyError: pass
def both():
    try: raise g()
    except* ValueError: raise
    except* TypeError: raise
def all_():
    try: raise g()
    except* ValueError: raise
    except* TypeError: pass
    except* KeyError: raise
def none():
    try: raise g()
    except* (ValueError, TypeError, KeyError) as e: print(sys.exc_info()[1] is e)
    print(sys.exc_info()[1])
    try: e
    except NameError as x: print(x)
def single():
    try: raise ValueError('one')
    except* ValueError as e: print(names(e))
def single2():
    try: raise ValueError('one')
    except* ValueError as e: raise
def single3():
    try: raise ValueError('one')
    except* TypeError as e: print('no')
def single4():
    try: raise ValueError('one')
    except* ValueError: 1 / 0
def inner():
    try:
        try: raise g()
        except* TypeError:
            try: raise KeyError('x')
            except KeyError: print('inner', names(sys.exc_info()[1]))
            print(len(sys.exc_info()[1].exceptions))
        else: print('else')
        finally: print('finally')
    except* KeyError as e: print(names(e))
def els():
    try: pass
    except* ValueError: print('no')
    else: return 'else'
def outer():
    try: raise IndexError('out')
    except IndexError:
        try: raise g()
        except* ValueError: raise OSError('new')
def loop():
    n = 0
    for i in range(300):
        try: raise ExceptionGroup('g', [ValueError(i), KeyError(i)] if i % 3 else [KeyError(i)])
        except* ValueError as e: n += e.exceptions[0].args[0]
        except* KeyError as e: n += 1
    return n
def notes():
    e = g(); e.add_note('n')
    try:
        try: raise e
        except* ValueError: raise
        except* KeyError: pass
    except* TypeError as x: print(x.__notes__, names(x))
class My(ExceptionGroup):
    def derive(self, xs): return My(self.message + '!', xs)
def mine():
    try: raise My('m', [ValueError(1), TypeError(2)])
    except* ValueError: raise
def bad():
    try: raise g()
    except* ExceptionGroup: pass
def bad2():
    try: raise g()
    except* [ValueError]: pass
for f in (again, named, new, two, both, all_, none, single, single2, single3, single4, inner, els, outer, loop, notes, mine, bad, bad2): run(f)
