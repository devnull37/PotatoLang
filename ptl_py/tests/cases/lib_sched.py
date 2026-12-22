import sched
import time


class Clock:
    def __init__(self):
        self.now = 100.0
        self.delays = []

    def time(self):
        return self.now

    def sleep(self, n):
        self.delays.append(n)
        self.now += n


c = Clock()
s = sched.scheduler(c.time, c.sleep)
log = []
a = s.enter(5, 2, log.append, ('b',))
s.enter(5, 1, log.append, argument=('a',))
s.enter(1, 1, lambda **kw: log.append(kw), kwargs={'k': 1})
x = s.enterabs(103.0, 1, log.append, ('cancelled',))
s.enterabs(110.0, 1, lambda: s.enter(2, 1, log.append, ('nested',)))
print(s.empty(), len(s.queue), [(e.time, e.priority) for e in s.queue])
s.cancel(x)
try:
    s.cancel(x)
except ValueError as e:
    print('!', e)
print(s.run(blocking=False), log)
s.run()
print(log, c.delays, c.now, s.empty(), s.queue)
print(a.time, a.priority, a.argument, a.kwargs)
real = sched.scheduler()
real.enter(0.01, 1, print, ('fired',))
real.enter(0, 1, print, ('first',))
start = time.monotonic()
real.run()
print(time.monotonic() - start >= 0.009)
