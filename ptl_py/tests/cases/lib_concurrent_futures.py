import concurrent.futures
from concurrent.futures import (ThreadPoolExecutor, ProcessPoolExecutor, Future, as_completed, wait, FIRST_COMPLETED,
                                ALL_COMPLETED, FIRST_EXCEPTION, TimeoutError, CancelledError, InvalidStateError)


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, str(e).split(' at 0x')[0])


def square(x):
    return x * x


def fail(x):
    if x == 2:
        raise KeyError(x)
    return x


with ThreadPoolExecutor(max_workers=4) as ex:
    fs = {ex.submit(square, i): i for i in range(6)}
    print(sorted((fs[f], f.result()) for f in as_completed(fs)))
    print(list(ex.map(square, range(5))))
    print(list(ex.map(pow, [2, 3, 4], [5, 2, 1])))
    f = ex.submit(fail, 2)
    f.exception()
    print(f.done(), f.running(), f.cancelled(), type(f.exception()).__name__)
    p(lambda: f.result())
    p(lambda: f.cancel())
    g = ex.map(fail, [1, 2, 3])
    p(lambda: next(g))
    p(lambda: next(g))
    done, not_done = wait([ex.submit(square, 3), f])
    print(len(done), len(not_done))
    r = wait([ex.submit(square, 1)], timeout=1, return_when=ALL_COMPLETED)
    print(len(r.done), r.not_done)
    d, n = wait([ex.submit(square, 1), ex.submit(square, 2)], return_when=FIRST_EXCEPTION)
    print(len(d), len(n))
    ex.submit(print, 'hello', 'world', sep=', ').result()
    print(sorted(f.result() for f in as_completed([ex.submit(square, 7)] * 3)))
    print(ex.submit(sorted, [3, 1, 2], reverse=True).result(timeout=5))

p(lambda: ex.submit(square, 1))
p(lambda: ThreadPoolExecutor(0))
p(lambda: ProcessPoolExecutor(-1))

with ProcessPoolExecutor() as px:
    print(list(px.map(square, range(4), chunksize=2)))
    print(px.submit(divmod, 7, 2).result())

with concurrent.futures.ThreadPoolExecutor(initializer=print, initargs=('init',)) as ex:
    print(ex.submit(abs, -3).result())

f = Future()
log = []
f.add_done_callback(lambda fut: log.append(('cb', fut.result())))
print(f.done(), f.running())
p(lambda: f.result(timeout=0.01))
p(lambda: f.set_result(10))
f.add_done_callback(lambda fut: log.append('late'))
print(log, f.done(), f.result())
try:
    f.set_result(11)
except InvalidStateError:
    print('invalid state')
g = Future()
print(g.cancel(), g.cancelled(), g.done(), g.cancel())
p(lambda: g.result())
p(lambda: g.exception())
try:
    g.result()
except CancelledError:
    print('cancelled')
h = Future()
print(h.set_running_or_notify_cancel(), h.running(), h.cancel())
h.set_exception(ValueError('nope'))
p(lambda: h.result())
p(lambda: h.exception())
i = Future()
p(lambda: list(as_completed([i], timeout=0.01)))
d, n = wait([i], timeout=0.01)
print(len(d), len(n))
print(TimeoutError is concurrent.futures.TimeoutError, issubclass(CancelledError, Exception), FIRST_COMPLETED)


class Doubler(ThreadPoolExecutor):
    def submit(self, fn, *args, **kwargs):
        return super().submit(lambda: fn(*args, **kwargs) * 2)


with Doubler(2) as ex:
    print(ex.submit(square, 4).result(), list(ex.map(square, [1, 2])))
