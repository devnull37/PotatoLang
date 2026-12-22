import sys
import threading
import time
from threading import Thread, Lock, RLock, Event, Semaphore, BoundedSemaphore, Condition, Barrier, Timer


def p(f):
    try:
        print(repr(f()))
    except BaseException as e:
        print('!', type(e).__name__, e)


results = []
lock = Lock()


def worker(i, scale=1):
    with lock:
        results.append(i * scale)


threads = [Thread(target=worker, args=(i,), kwargs={'scale': 10}) for i in range(8)]
for t in threads:
    t.start()
for t in threads:
    t.join()
print(sorted(results), lock.locked())
print([t.name for t in threads][:3])
print([t.is_alive() for t in threads][:3], threads[0].daemon)
p(lambda: threads[0].start())
p(lambda: Thread(target=worker, args=(1,)).join())
p(lambda: threading.current_thread().join())
p(lambda: threading.current_thread().name)
p(lambda: threading.main_thread().name)
p(lambda: threading.current_thread() is threading.main_thread())
p(lambda: threading.active_count())
p(lambda: [t.name for t in threading.enumerate()])


class Counter(Thread):
    def __init__(self, n):
        super().__init__(name=f'counter-{n}', daemon=True)
        self.n = n
        self.total = None

    def run(self):
        me = threading.current_thread()
        print(me.name, me is self, me.daemon, me.is_alive(), threading.active_count(), threading.get_ident() == me.ident,
              me.ident != threading.main_thread().ident)
        self.total = sum(range(self.n))


c = Counter(10)
print(c.ident, c.is_alive())
c.start()
c.join(1.0)
print(c.total, c.ident is not None)
p(lambda: setattr(c, 'daemon', False))
c.name = 'renamed'
print(c.name, c.getName())


def boom():
    raise ValueError('in thread')


t = Thread(target=boom)
t.start()
t.join()
print('after boom', t.is_alive())
t = Thread(target=sys.exit)
t.start()
print('after exit')
t = Thread(target=print, args=('a', 'b'), kwargs={'sep': '-'}, name='printer')
t.start()
print(t.name)

counter = 0
rl = RLock()


def inc():
    global counter
    with rl:
        with rl:
            counter += 1


ts = [Thread(target=inc) for _ in range(50)]
[t.start() for t in ts]
[t.join() for t in ts]
print(counter)

l = Lock()
p(lambda: l.acquire())
p(lambda: l.acquire(False))
p(lambda: l.acquire(blocking=False))
p(lambda: l.acquire(timeout=0.01))
p(lambda: l.acquire(False, 1))
p(lambda: l.locked())
p(lambda: l.release())
p(lambda: l.release())
with l as got:
    print(got, l.locked())
r = RLock()
p(lambda: r.release())
p(lambda: (r.acquire(), r.acquire(), r.release(), r.release()))

e = Event()
print(e.is_set(), e.wait(0.01))
e.set()
print(e.is_set(), e.wait(), e.wait(5))
e.clear()
print(e.is_set())

s = Semaphore(2)
p(lambda: (s.acquire(), s.acquire(), s.acquire(False), s.acquire(timeout=0.01), s.release(), s.release(), s.release()))
p(lambda: Semaphore(-1))
p(lambda: s.release(0))
p(lambda: s.acquire(False, 1))
b = BoundedSemaphore(1)
with b:
    print(b.acquire(blocking=False))
p(lambda: b.release())

cv = Condition()
with cv:
    cv.notify_all()
    cv.notify()
    p(lambda: cv.wait(0.01))
    p(lambda: cv.wait_for(lambda: 7))
    p(lambda: cv.wait_for(lambda: False, timeout=0.01))
p(lambda: cv.notify())
p(lambda: cv.wait())
p(lambda: Barrier(0))
p(lambda: Barrier(1).wait())
print(Barrier(3).parties, Barrier(3).n_waiting, Barrier(3).broken)

data = threading.local()
data.value = 'main'


def use_local():
    print(hasattr(data, 'value'))
    data.value = 'thread'
    print(data.value, sorted(data.__dict__))


t = Thread(target=use_local)
t.start()
t.join()
print(data.value)


class Context(threading.local):
    depth = 0

    def __init__(self, tag='t'):
        self.tag = tag
        self.items = []


ctx = Context('cfg')
ctx.items.append(1)
ctx.depth = 5


def use_ctx():
    ctx.items.append(2)
    print(ctx.tag, ctx.items, ctx.depth)


t = Thread(target=use_ctx)
t.start()
print(ctx.items, ctx.depth)

fired = []
tm = Timer(0.05, fired.append, args=['cancelled'])
tm.start()
tm.cancel()
tm.join()
t2 = Timer(0.01, fired.append, args=['ran'])
t2.start()
t2.join()
print(fired, t2.is_alive())
t3 = Timer(0.01, fired.append, ('slept',))
t3.start()
time.sleep(0.2)
print(fired)


def locked_task():
    acquired = lock.acquire(timeout=1)
    print('acquired', acquired)
    if acquired:
        lock.release()


with lock:
    pass
locked_task()
